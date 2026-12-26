use super::*;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc;

#[test]
fn motion_steps_use_the_same_review_path_locally_and_remotely() {
    let clip = Some(("flower", 5., 0.));
    let response=plan::parse(r#"[[layer {"kind":"clip","index":1,"volume":0.6,"keyframes":[{"at":0,"zoom":1},{"at":1,"zoom":1.3}]}]]
[[layer {"kind":"text","at":1,"duration":2,"animation":"bounce","text":"Hello"}]]"#,clip,None).unwrap();
    assert_eq!(response.steps.len(), 2);
    let local = plan::local("Textebene 1 bis 3 bounce „Hello“", clip, "");
    assert!(matches!(local.steps.as_slice(),[Step::Layer(x)] if x.kind=="text" && x.duration==2.));
    assert!(
        plan::parse(
            r#"[[layer {"kind":"image","path":"f.png","duration":3}]]"#,
            clip,
            None
        )
        .is_err()
    );
}

fn receive_request(stream: &TcpStream) -> Value {
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut size = 0;
    for line in reader.by_ref().lines() {
        let line = line.unwrap().to_lowercase();
        if line.is_empty() {
            break;
        }
        if let Some(value) = line.strip_prefix("content-length: ") {
            size = value.parse().unwrap()
        }
    }
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes).unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[test]
fn live_stream_precedes_final_event_and_hides_commands() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = Config::for_provider(Provider::Compatible);
    config.effort = Some("high".into());
    config.endpoint = format!("http://{}/v1", server.local_addr().unwrap());
    let (tx, rx) = mpsc::channel();
    let backend = std::thread::spawn(move || {
        let (mut peer, _) = server.accept().unwrap();
        let request = receive_request(&peer);
        assert_eq!(request["stream"], true);
        assert_eq!(request["reasoning_effort"], "high");
        assert!(
            request["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("@1 Rose")
        );
        let fragment = |s: &str| {
            format!(
                "data: {}\r\n\r\n",
                json!({"choices":[{"delta":{"content":s}}]})
            )
        };
        let first = fragment("Grüße");
        let second = fragment(" aus Berlin.\n[");
        let third = fragment("[keep 0 4]]\n[[split 2]]\n[[title Frühling]]");
        let end =
            "data: {\"choices\":[],\"usage\":{\"total_tokens\":48}}\r\n\r\ndata: [DONE]\r\n\r\n";
        write!(peer,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",first.len()+second.len()+third.len()+end.len()).unwrap();
        let split = first.find('ü').unwrap() + 1;
        peer.write_all(&first.as_bytes()[..split]).unwrap();
        peer.write_all(&first.as_bytes()[split..]).unwrap();
        // The server deliberately withholds all subsequent data until the
        // UI callback receives the very first fragment.
        assert_eq!(rx.recv_timeout(Duration::from_secs(3)).unwrap(), "Grüße");
        write!(peer, "{second}{third}{end}").unwrap();
    });
    let mut snapshots = vec![];
    let answer = run(
        &config,
        &[(true, "Trim".into())],
        Some(("Rose", 5., 0.)),
        vec![],
        "@1 Rose (5s)",
        Arc::new(AtomicBool::new(false)),
        |s| {
            tx.send(s.clone()).ok();
            snapshots.push(s)
        },
    )
    .unwrap();
    backend.join().unwrap();
    assert_eq!(
        answer.steps,
        vec![
            Step::Keep(0., 4.),
            Step::Split(2.),
            Step::Title("Frühling".into())
        ]
    );
    assert_eq!(answer.tokens, Some(48));
    assert_eq!(answer.text, "Grüße aus Berlin.");
    assert_eq!(snapshots.last(), Some(&answer.text));
    assert!(snapshots.iter().all(|s| !s.contains('[')));
}

#[test]
fn endpoint_without_stream_support_receives_one_nonstream_fallback() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut config = Config::for_provider(Provider::Ollama);
    config.endpoint = format!("http://{}/v1", server.local_addr().unwrap());
    let backend = std::thread::spawn(move || {
        for stream in [true, false] {
            let (mut peer, _) = server.accept().unwrap();
            let request = receive_request(&peer);
            assert_eq!(request["stream"], stream);
            let (status, body) = if stream {
                (
                    "400 Bad Request",
                    json!({"error":"Unsupported stream option"}),
                )
            } else {
                (
                    "200 OK",
                    json!({"choices":[{"message":{"content":"Completed.\n[[seek 1]]"}}]}),
                )
            };
            let body = serde_json::to_string_pretty(&body).unwrap();
            write!(peer,"HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    let reply = run(
        &config,
        &[(true, "Seek".into())],
        Some(("Rose", 5., 0.)),
        vec![],
        "",
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .unwrap();
    backend.join().unwrap();
    assert_eq!(reply.steps, vec![Step::Seek(1.)]);
    assert_eq!(reply.text, "Completed.");
}

#[test]
fn plan_is_ordered_and_rejects_partial_or_invalid_sequences() {
    let source = Some(("demo", 9., 0.));
    let outcome = plan::parse(
        "OK.\n[[keep 1 8]]\n[[remove 2 4]]\n[[note 3 5 Better ending]]\n[[seek 4.2]]",
        source,
        None,
    )
    .unwrap();
    assert_eq!(
        outcome.steps,
        vec![
            Step::Keep(1., 8.),
            Step::Remove(2., 4.),
            Step::Note(3., 5., "Better ending".into()),
            Step::Seek(4.2)
        ]
    );
    for invalid in [
        "[[keep 1 8]]\n[[seek 8]]",
        "[[seek NaN]]",
        "[[remove 0 9]]",
        "[[seek 1]]\n[broken]",
        "[[style 4]]",
        "[[use 0]]",
        "[[append -1]]",
        "[[title ]]",
        "[[seek -1]]",
        "[[note 3 2 reversed]]",
        "[[split 9]]",
        "[[remove 3 2]]",
        "[[delete_project]]",
    ] {
        assert!(plan::parse(invalid, source, None).is_err(), "{invalid}");
    }
    let outcome = plan::parse(
        "OK.\n[[use 1]]\n[[append 3]]\n[[style 2]]\n[[remove_silence]]\n[[captions]]",
        None,
        None,
    )
    .unwrap();
    assert_eq!(
        outcome.steps,
        vec![
            Step::Use(1),
            Step::Append(3),
            Step::Style(2),
            Step::RemoveSilence,
            Step::Captions
        ]
    );
    for fragment in ["Text.\n[", "Text.\n[[remove", "Text.\n[[remove 1 2]]"] {
        assert_eq!(plan::visible(fragment), "Text.")
    }
}

#[test]
fn durations_never_come_from_analysis_counts_or_numeric_filenames() {
    let catalog = "@1 Take (3) (6s).mov (12.34s) · Scene starts (4) 0.00s, 1.50s · Quiet ranges (8) 1.50–2.50s";
    let plan = plan::local("Use @1 and keep the last 2 seconds", None, catalog);
    assert_eq!(plan.steps, vec![Step::Use(1), Step::Keep(10.34, 12.34)]);
}

#[test]
fn local_clip_questions_are_read_only() {
    let context = "@1 First.mp4 (3s) · Scene starts (2) 0.0s, 1.5s\n@2 Last.mov (4s)";
    let result = plan::local("Welche Szenen hat @1?", None, context);
    assert!(result.steps.is_empty());
    assert!(result.text.contains("1.5s"));
    assert!(!result.text.contains("Last.mov"));
    let list = plan::local("List project clips", None, context);
    assert!(list.text.contains("First.mp4") && list.text.contains("Last.mov"));
    assert!(list.steps.is_empty());
    assert_eq!(
        plan::local("Springe zu @01:02.5", Some(("demo", 80., 0.)), context).steps,
        vec![Step::Seek(62.5)]
    );
}

#[test]
fn compound_local_edits_use_workspace_and_follow_the_current_timeline() {
    let source = Some(("demo", 30., 0.));
    let context = "@1 Start.mp4 (5s)\n@2 Outro.mov (00:06.5)";
    let cases = [
        (
            "Nutze @1 und hänge @2 an, entferne Pausen und füge Untertitel hinzu.",
            vec![
                Step::Use(1),
                Step::Append(2),
                Step::RemoveSilence,
                Step::Captions,
            ],
        ),
        (
            "Behalte die ersten 10 Sekunden, teile bei 4 und setze den Titel „Morgenlicht“.",
            vec![
                Step::Keep(0., 10.),
                Step::Split(4.),
                Step::Title("Morgenlicht".into()),
            ],
        ),
        (
            "Entferne 2–4 Sekunden und springe zu 00:01.",
            vec![Step::Remove(2., 4.), Step::Seek(1.)],
        ),
        (
            "Use @1 and append @2, then keep the last 2 seconds.",
            vec![Step::Use(1), Step::Append(2), Step::Keep(9.5, 11.5)],
        ),
        (
            "Split at 3.25, remove silence and add captions. Set title \"Rain and sun, 2025\".",
            vec![
                Step::Split(3.25),
                Step::RemoveSilence,
                Step::Captions,
                Step::Title("Rain and sun, 2025".into()),
            ],
        ),
        (
            "Gehe zu @00:02,3 und wähle den warmen Look",
            vec![Step::Seek(2.3), Step::Style(1)],
        ),
        (
            "Setze Notiz 0:03–0:06: Schnitt prüfen",
            vec![Step::Note(3., 6., "Schnitt prüfen".into())],
        ),
    ];
    for (prompt, wanted) in cases {
        let out = plan::local(prompt, source, context);
        assert_eq!(out.steps, wanted, "{prompt} → {}", out.text)
    }
    assert_eq!(
        plan::local("Use @1 and add captions", None, context).steps,
        vec![Step::Use(1), Step::Captions]
    );
    assert!(
        plan::local("Don't add subtitles", source, context)
            .steps
            .is_empty()
    );
}
