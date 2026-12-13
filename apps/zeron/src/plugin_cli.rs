use serde_json::{Value, json};
use zeron_cli::{PluginCommand, TemplateCommand};
use zeron_rpc::methods;

#[cfg(target_os = "linux")]
include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../design-lab/pen_assets.rs"));

pub(crate) async fn connect(
    ipc_port: u16,
    data_dir: &std::path::Path,
) -> anyhow::Result<zeron_rpc::RpcClient> {
    zeron_rpc::connect_ipc(ipc_port, Some(data_dir))
        .await
        .map_err(|_| {
            anyhow::anyhow!("Zeron isn't running here. Open it, or start it with `zeron headless`.")
        })
}

async fn call(
    client: &zeron_rpc::RpcClient,
    method: &'static str,
    params: Value,
) -> anyhow::Result<Value> {
    client
        .call(method, params)
        .await
        .map_err(|e| anyhow::anyhow!("{}", plain(e)))
}

pub async fn run_template(
    command: TemplateCommand,
    ipc_port: u16,
    data_dir: &std::path::Path,
) -> anyhow::Result<()> {
    use zeron_engine::plugins::{TEMPLATES_DIR, templates};
    let client = match connect(ipc_port, data_dir).await {
        Ok(client) => client,
        Err(_) if matches!(&command, TemplateCommand::Use { id } if id.trim() == templates::ZERON) =>
        {
            templates::use_template(&data_dir.join(TEMPLATES_DIR), templates::ZERON, None)
                .map_err(anyhow::Error::msg)?;
            println!("Using Zeron's own interface.");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    match command {
        TemplateCommand::List => {
            let list = call(&client, methods::LIST_TEMPLATES, json!({})).await?;
            for item in list["templates"].as_array().cloned().unwrap_or_default() {
                println!("{}", template_line(&item));
            }
            println!("Folder: {}", str_of(&list, "dir"));
        }
        TemplateCommand::Use { id } => {
            let reply = call(&client, methods::USE_TEMPLATE, json!({ "id": id })).await?;
            match str_of(&reply, "active") {
                templates::ZERON => println!("Using Zeron's own interface."),
                active => println!("Using {active}."),
            }
        }
        TemplateCommand::Create { id, name, from } => {
            let mut params = json!({ "id": id, "name": name.unwrap_or_else(|| id.clone()) });
            if let Some(from) = from {
                params["from"] = json!(from);
            }
            let reply = call(&client, methods::CREATE_TEMPLATE, params).await?;
            let files = reply["files"].as_array().map_or(0, Vec::len);
            println!(
                "Made {} in {} ({files} file{}).",
                str_of(&reply, "id"),
                str_of(&reply, "dir"),
                if files == 1 { "" } else { "s" }
            );
            println!("Use it with `zeron template use {}`.", str_of(&reply, "id"));
        }
        TemplateCommand::Status { id } => {
            let reply = call(&client, methods::TEMPLATE_STATUS, json!({ "id": id })).await?;
            let files = reply["files"].as_u64().unwrap_or(0);
            let inherits = reply["inherits"].as_u64().unwrap_or(0);
            println!(
                "{}{}: {files} file{}, {inherits} inherited from Zeron.",
                str_of(&reply, "id"),
                if reply["active"] == true {
                    " (in use)"
                } else {
                    ""
                },
                if files == 1 { "" } else { "s" },
            );
            if let Some(error) = reply["root_error"].as_str() {
                println!("Broken: {error}");
            }
            if let Some(errors) = reply["file_errors"].as_object() {
                for (rel, error) in errors {
                    println!(
                        "Error in {rel} (Zeron's own shows instead): {}",
                        error.as_str().unwrap_or("")
                    );
                }
            }
            for rel in reply["out_of_date"].as_array().cloned().unwrap_or_default() {
                println!(
                    "Out of date: {} (Zeron's own has changed since it was copied)",
                    rel.as_str().unwrap_or("")
                );
            }
        }
        TemplateCommand::Delete { id } => {
            let reply = call(&client, methods::DELETE_TEMPLATE, json!({ "id": id })).await?;
            println!("Deleted {}.", str_of(&reply, "deleted"));
            if str_of(&reply, "active") == templates::ZERON {
                println!("Using Zeron's own interface.");
            }
        }
    }
    Ok(())
}

fn template_line(item: &Value) -> String {
    let mut line = format!(
        "{}  {} {}",
        str_of(item, "id"),
        str_of(item, "name"),
        str_of(item, "version")
    )
    .trim_end()
    .to_owned();
    if item["active"] == true {
        line.push_str("  in use");
    }
    let status = str_of(item, "status");
    line.push_str(&format!("  {}", status.replace('_', " ")));
    if let Some(error) = item["error"].as_str() {
        line.push_str(&format!(" ({error})"));
    }
    line
}

pub async fn run(
    command: PluginCommand,
    ipc_port: u16,
    data_dir: &std::path::Path,
) -> anyhow::Result<()> {
    let client = connect(ipc_port, data_dir).await?;
    let call = |method: &'static str, params: Value| call(&client, method, params);
    match command {
        PluginCommand::DesignImport { path, name } => {
            import_pen(&client, path, name).await?;
        }
        PluginCommand::DesignRenderer => {
            use std::io::{BufRead, Write};
            // No network listener or plugin-provided process/path. The local
            // renderer initiates each exchange and can stop by closing stdin.
            for line in std::io::stdin().lock().lines() {
                let line = line?;
                anyhow::ensure!(line.len() <= 22 * 1024 * 1024, "Image too large");
                let args: Value = serde_json::from_str(&line)?;
                let method = if args["ticket"].is_string() {
                    "render_result"
                } else {
                    "render_next"
                };
                let response = call(
                    methods::CALL_PLUGIN_SERVICE,
                    json!({ "plugin": "design-lab", "method": method, "args": args, "timeout": 10 }),
                )
                .await?;
                anyhow::ensure!(response["ok"] == true, "{}", response["message"]);
                println!("{}", response["value"]);
                std::io::stdout().flush()?;
            }
        }
        PluginCommand::DesignImage { did, path } => {
            use base64::Engine;
            use std::io::Read;

            // Bytes go to the enabled plugin via the existing authenticated IPC.
            // The plugin receives neither a filesystem path nor a file capability.
            const LIMIT: u64 = 15 * 1024 * 1024;
            anyhow::ensure!(path.is_file(), "Choose a regular image file");
            let mut bytes = Vec::new();
            std::fs::File::open(path)?
                .take(LIMIT + 1)
                .read_to_end(&mut bytes)?;
            anyhow::ensure!(bytes.len() as u64 <= LIMIT, "Image exceeds 15 MiB");
            anyhow::ensure!(
                bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                    || bytes.starts_with(b"\xff\xd8\xff")
                    || bytes.starts_with(b"GIF87a")
                    || bytes.starts_with(b"GIF89a")
                    || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP")),
                "Expected PNG, JPEG, GIF or WebP"
            );
            let image = base64::engine::general_purpose::STANDARD.encode(bytes);
            let response = call(
                methods::CALL_PLUGIN_TOOL,
                json!({ "plugin": "design-lab", "tool": "design_media",
                        "args": { "did": did, "base64": image } }),
            )
            .await?;
            anyhow::ensure!(response["ok"] == true, "{}", response["message"]);
            let result = &response["value"];
            anyhow::ensure!(result["fill"].is_object(), "{}", result["error"]);
            println!("{}", result["fill"]);
        }
        PluginCommand::New {
            id,
            name,
            permissions,
        } => {
            let item = call(
                methods::NEW_PLUGIN,
                json!({ "id": id, "name": name.unwrap_or_else(|| id.clone()), "permissions": permissions }),
            )
            .await?;
            println!("Made {} in {}.", str_of(&item, "id"), str_of(&item, "dir"));
            println!("{}", line(&item));
        }
        PluginCommand::Sign { target } => {
            let path = std::path::Path::new(&target);
            let params = if target.contains('/') || path.is_dir() && !looks_like_id(&target) {
                let absolute = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                json!({ "path": absolute.display().to_string() })
            } else {
                json!({ "id": target })
            };
            let reply = call(methods::SIGN_PLUGIN, params).await?;
            let files = reply["files"].as_u64().unwrap_or(0);
            let name = reply["id"].as_str().map(str::to_owned).unwrap_or(target);
            println!(
                "Signed {name} as {} ({files} file{}).",
                author(&reply["author"]),
                if files == 1 { "" } else { "s" }
            );
        }
        PluginCommand::Verify { path } => {
            let absolute = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone().into());
            let reply = call(
                methods::VERIFY_PLUGIN,
                json!({ "path": absolute.display().to_string() }),
            )
            .await?;
            let status = str_of(&reply, "status");
            let by = author(&reply["author"]);
            match status {
                "ok" => println!("Signed by {by}. Its files match."),
                "unsigned" => println!("It isn't signed."),
                "tampered" => println!(
                    "{}.",
                    reply["author"]["reason"]
                        .as_str()
                        .unwrap_or("Its files don't match its signature")
                ),
                _ => println!("It's broken: {}", str_of(&reply, "error")),
            }
            if let Some(reason) = reply["author"]["reason"].as_str()
                && status == "ok"
            {
                println!("{reason}.");
            }
            if status != "ok" {
                std::process::exit(1);
            }
        }
        PluginCommand::List => {
            let list = call(methods::LIST_PLUGINS, json!({})).await?;
            let plugins = list["plugins"].as_array().cloned().unwrap_or_default();
            if plugins.is_empty() {
                println!("No plugins yet. Make one with `zeron plugin new <id>`.");
            }
            for item in &plugins {
                println!("{}", line(item));
            }
        }
        PluginCommand::Export { id, to } => {
            let mut params = json!({ "id": id });
            if let Some(to) = to {
                params["to"] = json!(to.display().to_string());
            }
            let reply = call(methods::EXPORT_PLUGIN, params).await?;
            println!(
                "Saved {id} to {} ({}).",
                str_of(&reply, "path"),
                size(reply["bytes"].as_u64().unwrap_or(0))
            );
            println!("Share that file: anyone installs it from the file or a link to it.");
        }
    }
    Ok(())
}

fn size(bytes: u64) -> String {
    match bytes {
        1 => "1 byte".into(),
        0..1024 => format!("{bytes} bytes"),
        1024..1_048_576 => format!("{:.1} KB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MB", bytes as f64 / 1_048_576.0),
    }
}

fn looks_like_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or("")
}

fn author(author: &Value) -> String {
    match str_of(author, "kind") {
        "you" => "you".into(),
        "verified" => match author["username"].as_str() {
            Some(name) => format!("@{name}"),
            None => "a verified author".into(),
        },
        _ => "someone unknown".into(),
    }
}

fn line(item: &Value) -> String {
    let status = str_of(item, "status");
    let mut line = format!(
        "{} {}  by {}  {}",
        str_of(item, "id"),
        str_of(item, "version"),
        author(&item["author"]),
        if status == "tampered" {
            "changed since you allowed it"
        } else {
            status
        }
    );
    if let Some(ask) = item["ask"]
        .as_array()
        .filter(|a| !a.is_empty() && status == "pending")
    {
        let ask: Vec<&str> = ask.iter().filter_map(Value::as_str).collect();
        line.push_str(&format!("  (asks for {})", ask.join(", ")));
    }
    if let Some(error) = item["error"].as_str() {
        line.push_str(&format!("  ({error})"));
    }
    line
}

fn plain(error: zeron_rpc::RpcError) -> String {
    match error {
        zeron_rpc::RpcError::Failed(message) => message,
        zeron_rpc::RpcError::UnknownMethod(_) => {
            "This Zeron is too old for plugins. Update it first.".into()
        }
        other => other.to_string(),
    }
}

async fn import_pen(
    client: &zeron_rpc::RpcClient,
    path: Option<std::path::PathBuf>,
    name: Option<String>,
) -> anyhow::Result<()> {
    let mut args = json!({});
    if let Some(path) = path {
        anyhow::ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("pen")),
            "Choose a .pen file"
        );
        let suggested = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Imported design");
        args["name"] = json!(suggested);
        // The CLI owns the file selection. Pass only contents to the plugin,
        // in the same bounded per-image messages the desktop picker uses.
        #[cfg(target_os = "linux")]
        let (text, files) = pen_assets::project(&path).ok_or_else(|| {
            anyhow::anyhow!("Choose a readable, regular .pen JSON file up to 24 MiB")
        })?;
        #[cfg(not(target_os = "linux"))]
        let (text, files) = {
            anyhow::ensure!(
                path.is_file() && path.metadata()?.len() <= 24 << 20,
                "Choose a .pen file up to 24 MiB"
            );
            (
                std::fs::read_to_string(path)?,
                Vec::<(String, String)>::new(),
            )
        };
        let mut assets = Vec::new();
        for (url, data) in files {
            if url.trim_start_matches("./").starts_with("images/") {
                let reply = call(client, methods::CALL_PLUGIN_SERVICE, json!({
                    "plugin":"design-lab", "method":"image_put", "args":{"base64":data}, "timeout":60
                })).await?;
                let key = reply["value"]["key"].as_str().ok_or_else(|| {
                    anyhow::anyhow!("Unable to import {url}: {}", reply["message"])
                })?;
                assets.push(json!({"url":url,"key":key}));
            } else {
                assets.push(json!({"url":url,"data":data}));
            }
        }
        args["text"] = Value::String(text);
        args["assets"] = Value::Array(assets);
    }
    if let Some(name) = name {
        args["name"] = Value::String(name);
    }
    let chat = std::env::var("ZERON_CHAT_ID")
        .ok()
        .filter(|v| !v.is_empty());
    loop {
        let response = call(
            client,
            methods::CALL_PLUGIN_TOOL,
            json!({
                "plugin":"design-lab", "tool":"design_import_pen","chatId":chat,"args":args
            }),
        )
        .await?;
        anyhow::ensure!(response["ok"] == true, "{}", response["message"]);
        let result = &response["value"];
        if let Some(error) = result["error"].as_str() {
            anyhow::bail!("{error}");
        }
        if result["status"] != "pending" {
            println!("{result}");
            return Ok(());
        }
        let ticket = result["ticket"]
            .as_str()
            .ok_or_else(|| anyhow::anyhow!("Missing picker ticket"))?;
        args = json!({"ticket":ticket});
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::size;

    #[test]
    fn sizes_read_in_plain_words() {
        assert_eq!(size(1), "1 byte");
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(12_595), "12.3 KB");
        assert_eq!(size(4_299_161), "4.1 MB");
    }
}
