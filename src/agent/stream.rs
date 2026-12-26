//! Streaming transports. Raw protocol, tool calls, provider reasoning and
//! hidden edit instructions never become chat text.
use super::*;
use std::{
    io::{BufRead, BufReader},
    sync::mpsc,
    thread,
};

type Completion = Result<(String, Option<u64>), String>;
const LIMIT: usize = 2_000_000;

pub(super) struct Preview<'a> {
    emit: &'a mut dyn FnMut(String),
    sent: String,
    last: Option<Instant>,
}

impl<'a> Preview<'a> {
    pub fn new(emit: &'a mut dyn FnMut(String)) -> Self {
        Self {
            emit,
            sent: String::new(),
            last: None,
        }
    }
    fn update(&mut self, raw: &str) {
        // Limit layout invalidations on fast providers, without delaying the
        // first token or the validated final reply.
        if self
            .last
            .is_some_and(|at| at.elapsed() < Duration::from_millis(32))
        {
            return;
        }
        self.finish(plan::visible(raw))
    }
    pub fn finish(&mut self, s: &str) {
        if !s.is_empty() && s != self.sent {
            self.last = Some(Instant::now());
            self.sent.clear();
            self.sent.push_str(s);
            (self.emit)(s.to_owned())
        }
    }
}

#[derive(Default)]
struct Response {
    text: String,
    tokens: Option<u64>,
    finished: bool,
}
impl Response {
    fn push(&mut self, delta: &str, preview: &mut Preview<'_>) -> Result<(), String> {
        if self.text.len().saturating_add(delta.len()) > LIMIT {
            return Err("Agent reply too large.".into());
        }
        self.text.push_str(delta);
        preview.update(&self.text);
        Ok(())
    }
    fn complete(self) -> Completion {
        if !self.finished {
            return Err("The response was interrupted. No changes were made.".into());
        }
        if self.text.trim().is_empty() {
            return Err("The agent returned no text.".into());
        }
        Ok((self.text, self.tokens))
    }
    fn event(&mut self, data: &Value, preview: &mut Preview<'_>) -> Result<(), String> {
        if !data["error"].is_null() {
            return Err("The provider reported a streaming error.".into());
        }
        self.tokens = token_count(data).or(self.tokens);
        let choice = &data["choices"][0];
        if let Some(fragment) = choice["delta"]["content"]
            .as_str()
            .or_else(|| data["message"]["content"].as_str())
        {
            self.push(fragment, preview)?;
        } else if let Some(answer) = choice["message"]["content"].as_str() {
            self.text.clear();
            self.push(answer, preview)?;
            self.finished = true;
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            if !matches!(reason, "stop" | "end_turn" | "completed") {
                return Err("The provider stopped before completing the reply.".into());
            }
            self.finished = true;
        }
        if data["done"] == true {
            self.finished = true
        }
        Ok(())
    }
}

pub(super) async fn http_completion(
    config: &Config,
    messages: Vec<Value>,
    preview: &mut Preview<'_>,
) -> Completion {
    let mut body = json!({"model":config.model.trim(),"stream":true,"messages":messages});
    if let Some(level) = &config.effort {
        body["reasoning_effort"] = json!(level);
    }
    // Optional extension; keep third-party endpoints compatible.
    if config
        .endpoint
        .trim()
        .starts_with("https://api.openai.com/")
    {
        body["stream_options"] = json!({"include_usage":true});
    }
    let mut res = send_request(config, Some(&body)).await?;
    if matches!(res.status().as_u16(), 400 | 422 | 501) {
        let original = http_error(&res);
        let error = read_json(res).await.unwrap_or_default();
        if !error.to_string().to_ascii_lowercase().contains("stream") {
            return Err(original);
        }
        // The server rejected the stream option before generation began.
        body.as_object_mut().unwrap().remove("stream_options");
        body["stream"] = Value::Bool(false);
        res = send_request(config, Some(&body)).await?;
    }
    if !res.status().is_success() {
        return Err(http_error(&res));
    }
    let mut response = Response::default();
    let mut pending = Vec::new();
    let mut received = 0usize;
    let mut json_mode = false;
    while let Some(chunk) = res.chunk().await.map_err(|e| e.without_url().to_string())? {
        received = received.saturating_add(chunk.len());
        if received > LIMIT * 4 {
            return Err("Agent reply too large.".into());
        }
        pending.extend_from_slice(&chunk);
        if json_mode {
            continue;
        }
        let mut consumed = 0;
        // Only decode whole lines, as a TCP packet may split a UTF-8 scalar.
        while let Some(end) = pending[consumed..].iter().position(|b| *b == b'\n') {
            let line = &pending[consumed..consumed + end];
            if line.starts_with(b"{") && serde_json::from_slice::<Value>(line).is_err() {
                json_mode = true;
                break;
            }
            if http_line(line, &mut response, preview)? {
                return response.complete();
            }
            consumed += end + 1;
        }
        pending.drain(..consumed);
    }
    if !pending.is_empty() {
        http_line(&pending, &mut response, preview)?;
    }
    response.complete()
}

fn http_line(
    bytes: &[u8],
    response: &mut Response,
    preview: &mut Preview<'_>,
) -> Result<bool, String> {
    let line = std::str::from_utf8(bytes)
        .map_err(|_| "Invalid agent text.")?
        .trim();
    if line.is_empty()
        || [":", "event:", "id:", "retry:"]
            .iter()
            .any(|s| line.starts_with(s))
    {
        return Ok(false);
    }
    let body = line.strip_prefix("data:").unwrap_or(line).trim();
    if body == "[DONE]" {
        response.finished = true;
        return Ok(true);
    }
    if body.is_empty() {
        return Ok(false);
    }
    let event = serde_json::from_str::<Value>(body).map_err(|_| "Invalid JSON from the agent.")?;
    response.event(&event, preview)?;
    Ok(false)
}

fn claude_event(
    line: &str,
    v: &Value,
    output: &mut Response,
    preview: &mut Preview<'_>,
) -> Result<(), String> {
    match v["type"].as_str() {
        Some("stream_event") if v["event"]["delta"]["type"] == "text_delta" => {
            if let Some(s) = v["event"]["delta"]["text"].as_str() {
                output.push(s, preview)?
            }
        }
        Some("result") => {
            let (answer, n) = claude_reply(line)?;
            output.text = answer;
            output.tokens = n;
            output.finished = true
        }
        _ => {}
    }
    Ok(())
}

fn codex_event(
    v: &Value,
    thread_id: &str,
    output: &mut Response,
    preview: &mut Preview<'_>,
) -> Result<(), String> {
    let p = &v["params"];
    if p["threadId"].as_str().is_some_and(|id| id != thread_id) {
        return Ok(());
    }
    match v["method"].as_str() {
        Some("item/started") if p["item"]["type"] == "agentMessage" => output.text.clear(),
        Some("item/agentMessage/delta") => {
            if let Some(s) = p["delta"].as_str() {
                output.push(s, preview)?
            }
        }
        Some("item/completed") if p["item"]["type"] == "agentMessage" => {
            if let Some(s) = p["item"]["text"].as_str() {
                output.text.clear();
                output.push(s, preview)?
            }
        }
        Some("thread/tokenUsage/updated") => {
            output.tokens = p["tokenUsage"]["last"]["totalTokens"]
                .as_u64()
                .or(output.tokens)
        }
        Some("turn/completed") => {
            if p["turn"]["status"] != "completed" {
                return Err("Codex did not complete the request.".into());
            }
            output.finished = true
        }
        Some("error") if p["willRetry"] != true => {
            return Err("Codex returned an error. Check login, model and limits.".into());
        }
        _ => {}
    }
    Ok(())
}

/// Keep both pipes responsive even if the provider stops reading. Cancellations
/// and deadlines remain effective during large base64 image writes.
struct Pipe {
    child: std::process::Child,
    tx: mpsc::Sender<String>,
    rx: mpsc::Receiver<String>,
    until: Instant,
}

impl Pipe {
    fn start(cmd: &mut Command, provider: Provider, cwd: &Path) -> Result<Self, String> {
        let mut child = cmd
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| format!("Could not launch {provider:?}."))?;
        let mut input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let (tx, writer) = mpsc::channel::<String>();
        thread::spawn(move || {
            while let Ok(msg) = writer.recv() {
                if input
                    .write_all(msg.as_bytes())
                    .and_then(|_| input.flush())
                    .is_err()
                {
                    return;
                }
                if provider == Provider::Claude {
                    return;
                }
            }
        });
        let (reader, rx) = mpsc::sync_channel(32);
        thread::spawn(move || {
            for line in BufReader::new(output).lines().map_while(Result::ok) {
                if line.len() > LIMIT || reader.send(line).is_err() {
                    return;
                }
            }
        });
        Ok(Self {
            child,
            tx,
            rx,
            until: Instant::now() + Duration::from_secs(120),
        })
    }
    fn send(&self, message: String) -> Result<(), String> {
        self.tx
            .send(message)
            .map_err(|_| "Agent stopped reading.".into())
    }
    fn json(&self, message: Value) -> Result<(), String> {
        self.send(format!("{message}\n"))
    }
    fn next(&self, cancel: &AtomicBool) -> Result<(String, Value), String> {
        loop {
            check_cancel(cancel)?;
            if Instant::now() > self.until {
                return Err("The agent timed out.".into());
            }
            match self.rx.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    if let Ok(v) = serde_json::from_str::<Value>(&line) {
                        return Ok((line, v));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => {
                    return Err(
                        "The CLI closed before sending a reply. Check the login and model.".into(),
                    );
                }
            }
        }
    }
    fn rpc(&self, id: u64, cancel: &AtomicBool) -> Result<Value, String> {
        loop {
            let (_, v) = self.next(cancel)?;
            if v["id"] == id {
                if !v["error"].is_null() {
                    return Err("Codex could not start a read-only thread.".into());
                }
                return Ok(v["result"].clone());
            }
        }
    }
}
impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn codex_init(config: &Config, cwd: &Path, cancel: &AtomicBool) -> Result<(Pipe, String), String> {
    let mut cmd = cli(Provider::Codex)?;
    cmd.arg("app-server");
    for setting in [
        "features.shell_tool=false",
        "features.unified_exec=false",
        "features.multi_agent=false",
        "features.apps=false",
        "memories.use_memories=false",
        "memories.generate_memories=false",
        "web_search=\"disabled\"",
        "mcp_servers={}",
        "features.hooks=false",
    ] {
        cmd.arg("-c").arg(setting);
    }
    let mut pipe = Pipe::start(&mut cmd, Provider::Codex, cwd)?;
    pipe.until = Instant::now() + Duration::from_secs(20);
    pipe.json(json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"lemon","version":"0.1.0"}}}))?;
    pipe.rpc(1, cancel)?;
    pipe.json(json!({"method":"initialized","params":{}}))?;
    let mut options = json!({
        "ephemeral":true,"approvalPolicy":"never","sandbox":"read-only","cwd":cwd,
        "modelProvider":"openai","developerInstructions":"You are Lemon's video editing agent. Use no tools. Follow the editing protocol in the supplied transcript. Never access local files.",
        "config":{"features.shell_tool":false,"features.unified_exec":false,"features.multi_agent":false,"web_search":"disabled","mcp_servers":{}}
    });
    if !config.model.trim().is_empty() {
        options["model"] = json!(config.model.trim());
    }
    pipe.json(json!({"id":2,"method":"thread/start","params":options}))?;
    let thread = pipe.rpc(2, cancel)?["thread"]["id"]
        .as_str()
        .ok_or("No Codex thread.")?
        .to_owned();
    pipe.until = Instant::now() + Duration::from_secs(120);
    Ok((pipe, thread))
}

pub(super) fn cli_completion(
    config: &Config,
    messages: &[Value],
    frames: &[Vec<u8>],
    cancel: &AtomicBool,
    preview: &mut Preview<'_>,
) -> Completion {
    check_cancel(cancel)?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let mut output = Response::default();
    if config.provider == Provider::Claude {
        let mut cmd = cli(Provider::Claude)?;
        chat_args(&mut cmd, config, frames.len());
        let pipe = Pipe::start(&mut cmd, config.provider, dir.path())?;
        pipe.send(cli_input(config.provider, messages, frames))?;
        while !output.finished {
            let (line, event) = pipe.next(cancel)?;
            claude_event(&line, &event, &mut output, preview)?;
        }
    } else {
        let (pipe, thread) = match codex_init(config, dir.path(), cancel) {
            Ok(session) => session,
            Err(_) => {
                // Older CLI builds may not implement the app-server protocol.
                // Only fall back before a user prompt has been sent.
                check_cancel(cancel)?;
                return codex_fallback(config, messages, frames, cancel);
            }
        };
        let prompt = cli_input(config.provider, messages, frames);
        let mut input = vec![json!({"type":"text","text":prompt,"text_elements":[]})];
        for frame in frames {
            input.push(json!({"type":"image","url":format!("data:image/jpeg;base64,{}",STANDARD.encode(frame))}));
        }
        check_cancel(cancel)?;
        pipe.json(codex_turn(&thread, input, config))?;
        while !output.finished {
            let (_, event) = pipe.next(cancel)?;
            if event["id"] == 3 && !event["error"].is_null() {
                return Err("Codex rejected the request. Check your model and login.".into());
            }
            if event.get("id").is_some() && event.get("method").is_some() {
                return Err(
                    "The agent requested an unsupported operation. No changes were made.".into(),
                );
            }
            codex_event(&event, &thread, &mut output, preview)?;
        }
    }
    output.complete()
}

fn codex_turn(thread: &str, input: Vec<Value>, config: &Config) -> Value {
    let mut turn = json!({"method":"turn/start","id":3,"params":{"threadId":thread,"input":input}});
    if let Some(level) = &config.effort {
        turn["params"]["effort"] = json!(level);
    }
    turn
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn effort_is_opt_in_and_applies_to_the_current_turn() {
        let mut config = Config::for_provider(Provider::Codex);
        assert!(
            codex_turn("id", vec![], &config)["params"]
                .get("effort")
                .is_none()
        );
        config.effort = Some("xhigh".into());
        assert_eq!(
            codex_turn("id", vec![], &config)["params"]["effort"],
            "xhigh"
        );
        for provider in [Provider::Codex, Provider::Claude] {
            let mut cmd = Command::new("test");
            config.provider = provider;
            chat_args(&mut cmd, &config, 0);
            let args = cmd
                .get_args()
                .map(|v| v.to_string_lossy())
                .collect::<Vec<_>>()
                .join(" ");
            assert!(args.contains(if provider == Provider::Codex {
                "model_reasoning_effort=\"xhigh\""
            } else {
                "--effort xhigh"
            }));
        }
    }

    #[test]
    fn cli_messages_show_only_visible_text_and_do_not_repeat_final_response() {
        let mut shown = Vec::new();
        let mut emit = |s| shown.push(s);
        let mut preview = Preview::new(&mut emit);
        let mut response = Response::default();
        for event in [
            json!({"method":"item/agentMessage/delta","params":{"threadId":"other","delta":"wrong"}}),
            json!({"method":"item/reasoning/textDelta","params":{"threadId":"main","delta":"hidden"}}),
            json!({"method":"item/agentMessage/delta","params":{"threadId":"main","delta":"Ready.\n["}}),
            json!({"method":"item/agentMessage/delta","params":{"threadId":"main","delta":"[seek 2]]"}}),
            json!({"method":"item/completed","params":{"threadId":"main","item":{"type":"agentMessage","text":"Ready.\n[[seek 2]]"}}}),
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"main","tokenUsage":{"last":{"totalTokens":32}}}}),
            json!({"method":"turn/completed","params":{"threadId":"main","turn":{"status":"completed"}}}),
        ] {
            codex_event(&event, "main", &mut response, &mut preview).unwrap();
        }
        assert_eq!(
            response.complete().unwrap(),
            ("Ready.\n[[seek 2]]".into(), Some(32))
        );
        assert_eq!(shown, vec!["Ready."]);

        let mut shown = Vec::new();
        let mut emit = |s| shown.push(s);
        let mut preview = Preview::new(&mut emit);
        let mut response = Response::default();
        for event in [
            json!({"type":"stream_event","event":{"delta":{"type":"thinking_delta","thinking":"hidden"}}}),
            json!({"type":"stream_event","event":{"delta":{"type":"text_delta","text":"Ready."}}}),
            json!({"type":"result","result":"Ready.\n[[seek 2]]","usage":{"input_tokens":13,"output_tokens":7}}),
        ] {
            claude_event(&event.to_string(), &event, &mut response, &mut preview).unwrap();
        }
        assert_eq!(
            response.complete().unwrap(),
            ("Ready.\n[[seek 2]]".into(), Some(20))
        );
        assert_eq!(shown, vec!["Ready."]);
    }

    #[test]
    fn interrupted_stream_cannot_become_an_edit() {
        let mut response = Response::default();
        let mut discard = |_: String| {};
        let mut preview = Preview::new(&mut discard);
        response
            .event(
                &json!({"choices":[{"delta":{"content":"Done.\n[[seek 3]]"}}]}),
                &mut preview,
            )
            .unwrap();
        assert!(response.complete().is_err());
    }

    #[test]
    #[ignore = "requires a local Codex CLI, opens only an empty ephemeral thread with no turn"]
    fn local_codex_protocol_handshake() {
        let dir = tempfile::tempdir().unwrap();
        let (_pipe, id) = codex_init(
            &Config::for_provider(Provider::Codex),
            dir.path(),
            &AtomicBool::new(false),
        )
        .unwrap();
        assert!(!id.is_empty());
    }
}
