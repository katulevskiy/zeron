use std::cell::{Cell, RefCell};

use serde_json::{Value as Json, json};
use zgx_desktop::WindowContext;
use zgx_script::{ScriptHost, Shared, Value};

use crate::engine;
use crate::plugins::json_value;

const SHOWN: usize = 3;

thread_local! {
    static WINDOWS: RefCell<Vec<Shared>> = const { RefCell::new(Vec::new()) };
    static SAID: RefCell<Json> = RefCell::new(quiet());
    static WATCH: RefCell<Option<engine::rpc::Watch>> = const { RefCell::new(None) };
    static FOLLOWING: Cell<bool> = const { Cell::new(false) };
}

fn quiet() -> Json {
    json!({ "pressure": "normal", "mode": "warn", "locked": false, "agents": [] })
}

fn gigabytes(bytes: &Json) -> f64 {
    let bytes = bytes.as_f64().unwrap_or(0.0);
    (bytes / 1e8).round() / 10.0
}

pub fn shown(status: &Json) -> Json {
    let snapshot = &status["snapshot"];
    let agents: Vec<Json> = snapshot["agents"]
        .as_array()
        .into_iter()
        .flatten()
        .take(SHOWN)
        .map(|agent| {
            let heaviest = &agent["heaviest"];
            json!({
                "pid": agent["pid"],
                "chat": agent["chatId"],
                "program": agent["program"].as_str().unwrap_or_default(),
                "gb": gigabytes(&agent["bytes"]),
                "heaviest": if heaviest.is_object() {
                    json!({
                        "pid": heaviest["pid"],
                        "name": heaviest["name"].as_str().unwrap_or_default(),
                        "gb": gigabytes(&heaviest["bytes"]),
                    })
                } else {
                    Json::Null
                },
            })
        })
        .collect();
    json!({
        "pressure": snapshot["pressure"].as_str().unwrap_or("normal"),
        "mode": status["mode"].as_str().unwrap_or("warn"),
        "locked": status["locked"].as_bool().unwrap_or(false),
        "agents": agents,
        "free_gb": gigabytes(&snapshot["host"]["available"]),
        "total_gb": gigabytes(&snapshot["host"]["total"]),
    })
}

fn tell(said: Json) {
    let value = json_value(&said);
    SAID.with(|s| *s.borrow_mut() = said);
    WINDOWS.with(|w| {
        for shared in w.borrow().iter() {
            shared.set(value.clone());
        }
    });
}

pub fn install(_cx: &mut WindowContext, host: &ScriptHost) {
    let said = SAID.with(|s| json_value(&s.borrow()));
    WINDOWS.with(|w| w.borrow_mut().push(host.shared("engine.memory", said)));
    install_stop(host);
    if FOLLOWING.with(|f| f.replace(true)) {
        return;
    }
    engine::get().on_connect(|rpc| {
        let watch = rpc.watch_ending(
            "WatchMemoryGuard",
            json!({}),
            |status| tell(shown(&status)),
            |why| {
                if !why.to_ascii_lowercase().contains("unknown method") {
                    eprintln!("zeron-zgx: memory guard: the watch ended: {why}");
                }
                tell(quiet());
            },
        );
        WATCH.with(|w| *w.borrow_mut() = Some(watch));
    });
}

fn install_stop(host: &ScriptHost) {
    host.async_action("engine.memory_stop", |args| {
        let pid = args.field("pid").and_then(Value::as_f64).unwrap_or(0.0) as i64;
        let whole = matches!(args.field("whole"), Some(Value::Bool(true)));
        let allowed = crate::plugins::preview::refuse("engine.memory_stop");
        async move {
            allowed?;
            if pid <= 0 {
                return Err("invalid".into());
            }
            engine::get()
                .call("ForceStopMemory", json!({ "agentPid": pid, "wholeAgent": whole }))
                .await
                .map(|_| Value::Nil)
                .map_err(|error| match engine::outcome(&error) {
                    "failed" => error,
                    other => other.into(),
                })
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    #[test]
    fn the_banner_gets_the_three_heaviest_in_gigabytes() {
        let status = json!({
            "mode": "autoStop",
            "locked": false,
            "snapshot": {
                "atMs": 1,
                "pressure": "critical",
                "mode": "autoStop",
                "host": { "total": 64_000_000_000u64, "available": 900_000_000u64, "swapTotal": 0, "swapUsed": 0 },
                "agents": [
                    { "pid": 10, "chatId": "c1", "program": "claude", "bytes": 14_230_000_000u64,
                      "heaviest": { "pid": 11, "name": "cargo test", "bytes": 12_000_000_000u64 } },
                    { "pid": 20, "chatId": null, "program": "codex", "bytes": 3_000_000_000u64, "heaviest": null },
                    { "pid": 30, "program": "claude", "bytes": 1_000_000_000u64 },
                    { "pid": 40, "program": "claude", "bytes": 500_000_000u64 },
                ],
            },
        });
        let shown = super::shown(&status);
        assert_eq!(shown["pressure"], "critical");
        assert_eq!(shown["mode"], "autoStop");
        assert_eq!(shown["free_gb"], 0.9);
        let agents = shown["agents"].as_array().unwrap();
        assert_eq!(agents.len(), 3);
        assert_eq!(agents[0]["gb"], 14.2);
        assert_eq!(agents[0]["chat"], "c1");
        assert_eq!(agents[0]["heaviest"]["name"], "cargo test");
        assert_eq!(agents[0]["heaviest"]["gb"], 12.0);
        assert!(agents[1]["heaviest"].is_null());
        assert!(agents[1]["chat"].is_null());
    }

    #[test]
    fn the_banner_and_setting_scripts_pass() {
        let ui = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("ui");
        let report = zgx_script::test_runner::run(&ui, Some("memory guard:"), |outcome| {
            if let Some(failure) = &outcome.failure {
                eprintln!("{}: {failure}", outcome.name);
            }
        })
        .expect("memory guard tests load");
        assert_eq!(report.outcomes.len(), 7, "every memory guard case runs");
        assert_eq!(report.failed(), 0, "{report:?}");
    }

    #[test]
    fn no_snapshot_yet_is_normal() {
        let shown = super::shown(&json!({ "mode": "off", "locked": true, "snapshot": null }));
        assert_eq!(shown["pressure"], "normal");
        assert_eq!(shown["mode"], "off");
        assert_eq!(shown["locked"], true);
        assert!(shown["agents"].as_array().unwrap().is_empty());
    }
}
