//! Read subscription limits and the model picker with one short-lived CLI.
//! Only control messages are sent. Neither protocol starts a chat turn.
use crate::agent::{Provider, cli};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    process::Stdio,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug)]
pub struct WindowUsage {
    pub used: f64,
    pub reset: Option<jiff::Timestamp>,
}

/// Five-hour and seven-day windows. An absent window is different from 0% used.
pub type Usage = [Option<WindowUsage>; 2];
#[derive(Debug, Clone)]
pub struct ModelInfo {
    pub id: String,
    pub display_name: Option<String>,
    pub is_default: bool,
    pub levels: Option<Vec<String>>,
}
pub type Snapshot = (Result<Usage, String>, Result<Vec<ModelInfo>, String>);

fn limits(provider: Provider, reply: &Value) -> Usage {
    let mut windows = [None, None];
    match provider {
        Provider::Codex => {
            let data = &reply["result"]["rateLimits"];
            for w in [&data["primary"], &data["secondary"]] {
                let index = match w["windowDurationMins"].as_i64() {
                    Some(300) => 0,
                    Some(10080) => 1,
                    _ => continue,
                };
                if let Some(used) = w["usedPercent"].as_f64() {
                    windows[index] = Some(WindowUsage {
                        used,
                        reset: w["resetsAt"]
                            .as_i64()
                            .and_then(|v| jiff::Timestamp::from_second(v).ok()),
                    });
                }
            }
        }
        Provider::Claude => {
            let data = &reply["response"]["response"]["rate_limits"];
            for (index, key) in ["five_hour", "seven_day"].into_iter().enumerate() {
                let w = &data[key];
                if let Some(used) = w["utilization"].as_f64() {
                    windows[index] = Some(WindowUsage {
                        used,
                        reset: w["resets_at"].as_str().and_then(|v| v.parse().ok()),
                    });
                }
            }
        }
        _ => {}
    }
    windows
}

fn model_ids(provider: Provider, reply: &Value) -> Vec<ModelInfo> {
    let (items, field) = match provider {
        Provider::Codex => (&reply["result"]["data"], "model"),
        Provider::Claude => (&reply["response"]["response"]["models"], "value"),
        _ => return vec![],
    };
    let mut ids = Vec::new();
    for item in items.as_array().into_iter().flatten() {
        let Some(id) = item[field].as_str().or_else(|| item["id"].as_str()) else {
            continue;
        };
        if item["hidden"] == true
            || id == "default"
            || id.is_empty()
            || ids.iter().any(|v: &ModelInfo| v.id == id)
        {
            continue;
        }
        let levels = if item["supportsEffort"] == false {
            Some(vec![])
        } else {
            item["supportedReasoningEfforts"]
                .as_array()
                .or_else(|| item["supportedEffortLevels"].as_array())
                .map(|values| {
                    let mut levels = vec![];
                    for v in values {
                        if let Some(name) = v["reasoningEffort"].as_str().or_else(|| v.as_str())
                            && !name.is_empty()
                            && name.len() <= 24
                            && name
                                .bytes()
                                .all(|c| c.is_ascii_lowercase() || c == b'-' || c == b'_')
                            && name != "auto"
                            && !levels.iter().any(|s| s == name)
                        {
                            levels.push(name.to_string());
                        }
                    }
                    levels
                })
        };
        ids.push(ModelInfo {
            id: id.to_owned(),
            display_name: item["displayName"]
                .as_str()
                .or_else(|| item["display_name"].as_str())
                .map(str::trim)
                .filter(|name| {
                    !name.is_empty() && *name != id && !name.chars().any(char::is_control)
                })
                .map(str::to_owned),
            is_default: item["isDefault"] == true || item["is_default"] == true,
            levels,
        });
    }
    ids
}

pub fn snapshot(provider: Provider) -> Snapshot {
    query(provider).unwrap_or_else(|e| (Err(e.clone()), Err(e)))
}

fn query(provider: Provider) -> Result<Snapshot, String> {
    let mut cmd = cli(provider)?;
    // Ignore project-local scripts and settings from the app's launch directory.
    let cwd = tempfile::tempdir().map_err(|e| e.to_string())?;
    cmd.current_dir(cwd.path());
    let (init, usage) = match provider {
        Provider::Codex => {
            cmd.arg("app-server");
            (
                json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"lemon","version":env!("CARGO_PKG_VERSION")}}}),
                json!({"id":2,"method":"account/rateLimits/read"}),
            )
        }
        Provider::Claude => {
            cmd.args([
                "--setting-sources",
                "project",
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--strict-mcp-config",
                "--no-session-persistence",
                "--disable-slash-commands",
                "--tools",
                "",
            ]);
            (
                json!({"type":"control_request","request_id":"1","request":{"subtype":"initialize"}}),
                json!({"type":"control_request","request_id":"2","request":{"subtype":"get_usage"}}),
            )
        }
        _ => return Err("Usage is available for Codex and Claude Code.".into()),
    };
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("Could not start the CLI. {e}"))?;
    let mut input = child.stdin.take().unwrap();
    let output = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::sync_channel(4);
    thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            let Ok(reply) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if tx.send(reply).is_err() {
                break;
            }
        }
    });

    let mut windows = None;
    let mut models = None;
    let deadline = Instant::now() + Duration::from_secs(30);
    if writeln!(input, "{init}").is_ok() {
        while let Ok(reply) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            if Instant::now() >= deadline {
                break;
            }
            if reply["id"] == 1 || reply["response"]["request_id"] == "1" {
                if provider == Provider::Claude {
                    // Claude's initialize response already includes the model list.
                    models = Some(model_ids(provider, &reply));
                } else if writeln!(input, "{}", json!({"method":"initialized"})).is_err() {
                    break;
                }
                if writeln!(input, "{usage}").is_err() {
                    break;
                }
                if provider == Provider::Codex
                    && writeln!(
                        input,
                        "{}",
                        json!({"id":3,"method":"model/list","params":{"limit":100}})
                    )
                    .is_err()
                {
                    break;
                }
            } else if reply["id"] == 2 || reply["response"]["request_id"] == "2" {
                windows = Some(limits(provider, &reply));
            } else if reply["id"] == 3 {
                models = Some(model_ids(provider, &reply));
            }
            if windows.is_some() && models.is_some() {
                break;
            }
        }
    }
    drop(input);
    let _ = child.kill();
    let _ = child.wait();
    Ok((
        windows
            .filter(|w| w.iter().any(Option::is_some))
            .ok_or_else(|| "Usage limits unavailable. Check CLI sign-in and connection.".into()),
        models
            .filter(|m| !m.is_empty())
            .ok_or_else(|| "Model list unavailable.".into()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codex_weekly_only_and_unsorted_windows() {
        let mut reply = json!({"result":{"rateLimits":{
            "primary":{"windowDurationMins":10080,"usedPercent":72,"resetsAt":1798322322},
            "secondary":null
        }}});
        let windows = limits(Provider::Codex, &reply);
        assert!(windows[0].is_none());
        assert_eq!(windows[1].unwrap().used, 72.);
        assert_eq!(windows[1].unwrap().reset.unwrap().as_second(), 1798322322);
        reply["result"]["rateLimits"]["secondary"] =
            json!({"windowDurationMins":300,"usedPercent":4.5});
        let short = limits(Provider::Codex, &reply)[0].unwrap();
        assert_eq!(short.used, 4.5);
        assert!(short.reset.is_none());
    }

    #[test]
    fn claude_offset_and_zero_utilization() {
        let reply = json!({"response":{"response":{"rate_limits":{
            "seven_day":{"utilization":0,"resets_at":"2026-12-29T00:00:00+01:00"}
        }}}});
        let windows = limits(Provider::Claude, &reply);
        assert!(windows[0].is_none());
        assert_eq!(windows[1].unwrap().used, 0.);
        assert_eq!(
            windows[1].unwrap().reset.unwrap().to_string(),
            "2026-12-28T23:00:00Z"
        );
    }

    #[test]
    fn models_keep_provider_order_and_skip_hidden_duplicates() {
        let reply = json!({"result":{"data":[{"model":"z"},{"model":"a","hidden":true},{"id":"b"},{"model":"z"}]}});
        assert_eq!(
            model_ids(Provider::Codex, &reply)
                .into_iter()
                .map(|m| m.id)
                .collect::<Vec<_>>(),
            ["z", "b"]
        );
        let reply = json!({"response":{"response":{"models":[{"value":"default"},{"value":"sonnet","displayName":"Sonnet"}]}}});
        assert_eq!(model_ids(Provider::Claude, &reply)[0].id, "sonnet");
    }
    #[test]
    fn claude_aliases_keep_live_version_labels_and_invocation_ids() {
        let reply = json!({"response":{"response":{"models":[
            {"value":"default","displayName":"Default (recommended)"},
            {"value":"opus","displayName":"Opus 5.6"},
            {"value":"sonnet","displayName":"Sonnet 5.6"},
            {"value":"claude-opus-5-5","displayName":"Opus 5.5"}
        ]}}});
        let list = model_ids(Provider::Claude, &reply);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, "opus");
        assert_eq!(list[0].display_name.as_deref(), Some("Opus 5.6"));
        assert_eq!(list[1].display_name.as_deref(), Some("Sonnet 5.6"));
        assert_eq!(list[2].id, "claude-opus-5-5");
    }
    #[test]
    fn slider_uses_advertised_levels() {
        let reply = json!({"result":{"data":[{"model":"example","isDefault":true,"supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"xhigh"},{"reasoningEffort":"max"}]}]}});
        let list = model_ids(Provider::Codex, &reply);
        assert_eq!(list[0].levels.as_ref().unwrap(), &["low", "xhigh", "max"]);
        assert!(list[0].is_default);
        let reply = json!({"response":{"response":{"models":[{"value":"a","supportsEffort":false},{"value":"b","supportedEffortLevels":["medium","high"]}]}}});
        let list = model_ids(Provider::Claude, &reply);
        assert!(list[0].levels.as_ref().unwrap().is_empty());
        assert_eq!(list[1].levels.as_ref().unwrap(), &["medium", "high"]);
    }

    #[test]
    #[ignore = "reads signed-in subscription limits through both local CLIs"]
    fn live_cli_snapshots() {
        for p in [Provider::Codex, Provider::Claude] {
            let (usage, models) = snapshot(p);
            assert!(usage.unwrap().iter().any(Option::is_some));
            assert!(!models.unwrap().is_empty());
        }
    }
}
