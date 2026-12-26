use crate::{codex_quota, SharedQuotaState};
use serde_json::json;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tauri::{AppHandle, Manager, State};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;

macro_rules! bundled {
    ($path:literal) => {
        (
            $path,
            include_bytes!(concat!("../../codex-plugin/", $path)).as_slice(),
        )
    };
}

#[cfg(any(target_os = "macos", test))]
fn mac_hooks(contents: &[u8], node: &Path) -> Result<Vec<u8>, String> {
    // Codex launched from Finder may have a different PATH than the pet.
    let node = node
        .to_str()
        .ok_or("Node 路径不是 UTF-8")?
        .replace('\'', "'\\''");
    let mut config: serde_json::Value =
        serde_json::from_slice(contents).map_err(|e| e.to_string())?;
    for groups in config["hooks"]
        .as_object_mut()
        .ok_or("缺少 Hooks")?
        .values_mut()
    {
        for group in groups.as_array_mut().ok_or("无效的 Hook 分组")? {
            for hook in group["hooks"].as_array_mut().ok_or("无效的 Hook 列表")? {
                hook["command"] = json!(format!(r#"'{node}' "$PLUGIN_ROOT/hooks/notify.cjs""#));
            }
        }
    }
    serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())
}

fn unpack(root: &Path, node_path: &Path) -> Result<(), String> {
    let (hooks_name, hooks) = bundled!("plugins/dragon-pet/hooks/hooks.json");
    #[cfg(target_os = "macos")]
    let hooks = &mac_hooks(hooks, node_path)?[..];
    #[cfg(not(target_os = "macos"))]
    let _ = node_path;
    for (name, contents) in [
        bundled!(".agents/plugins/marketplace.json"),
        bundled!("plugins/dragon-pet/.codex-plugin/plugin.json"),
        (hooks_name, hooks),
        bundled!("plugins/dragon-pet/hooks/notify.cjs"),
    ] {
        let path = root.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).map_err(|e| e.to_string())?;
        if path.exists() {
            if std::fs::read(&path).map_err(|e| e.to_string())? != contents {
                return Err(format!("本地插件文件已改动，未覆盖 {}", path.display()));
            }
        } else {
            std::fs::write(path, contents).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

async fn run(mut cmd: Command) -> Result<(), String> {
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let out = tokio::time::timeout(Duration::from_secs(30), cmd.kill_on_drop(true).output())
        .await
        .map_err(|_| "安装超时，请检查 Codex")?
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!(
            "{} {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

#[tauri::command]
pub async fn codex_plugin_status(state: State<'_, SharedQuotaState>) -> Result<String, String> {
    let exe = codex_quota::locate_codex_exe(state.inner()).await?;
    let mut cmd = codex_quota::command(&exe)?;
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .arg("app-server")
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut stdin = child.stdin.take().ok_or("无法打开 Codex 输入流")?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("无法打开 Codex 输出流")?).lines();
    let check = async {
        codex_quota::rpc_call(
            &mut stdin,
            &mut lines,
            1,
            "initialize",
            json!({
                "clientInfo":{"name":"dragon_pet_setup","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":true}
            }),
        )
        .await?;
        let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
        codex_quota::rpc_call(
            &mut stdin,
            &mut lines,
            2,
            "hooks/list",
            json!({"cwds":[cwd]}),
        )
        .await
    };
    let result = tokio::time::timeout(Duration::from_secs(12), check)
        .await
        .map_err(|_| "读取插件状态超时")??;
    let hooks = result
        .pointer("/data/0/hooks")
        .and_then(|v| v.as_array())
        .ok_or("未返回 Hooks 状态")?;
    let ours: Vec<_> = hooks
        .iter()
        .filter(|h| h["pluginId"] == "dragon-pet@white-dragon")
        .collect();
    if ours.is_empty() {
        return Ok("missing".into());
    }
    if ours.iter().any(|h| h["enabled"] == false) {
        return Ok("disabled".into());
    }
    if ours.len() < 6 || ours.iter().any(|h| h["trustStatus"] != "trusted") {
        return Ok("review".into());
    }
    Ok("ready".into())
}

// Only invoked by the explicit install button. Hook review always belongs to Codex.
#[tauri::command]
pub async fn install_codex_plugin(
    app: AppHandle,
    state: State<'_, SharedQuotaState>,
) -> Result<(), String> {
    let exe = codex_quota::locate_codex_exe(state.inner()).await?;
    let root = app
        .path()
        .app_local_data_dir()
        .map_err(|e| e.to_string())?
        .join("white-dragon-0.1.1");
    #[cfg(target_os = "macos")]
    let node_path = crate::mac_tools::search_dirs()
        .into_iter()
        .map(|dir| dir.join("node"))
        .find(|p| crate::mac_tools::executable(p))
        .ok_or("找不到 Node.js 18+，请安装 Node.js 或从配置好 PATH 的终端启动桌宠")?;
    #[cfg(not(target_os = "macos"))]
    let node_path = std::path::PathBuf::from("node");
    let mut node = Command::new(&node_path);
    node.args([
        "-e",
        "if (parseInt(process.versions.node) < 18) process.exit(1)",
    ]);
    run(node)
        .await
        .map_err(|e| format!("请先安装 Node.js 18+ 并重启桌宠。{e}"))?;
    unpack(&root, &node_path)?;
    let mut add = codex_quota::command(&exe)?;
    add.args(["plugin", "marketplace", "add"]).arg(&root);
    run(add).await?;
    let mut install = codex_quota::command(&exe)?;
    install.args(["plugin", "add", "dragon-pet@white-dragon"]);
    run(install).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finder_hooks_use_quoted_node_and_plugin_paths() {
        let (_, original) = bundled!("plugins/dragon-pet/hooks/hooks.json");
        let bytes = mac_hooks(original, Path::new("/Users/O'Brien Test/node")).unwrap();
        let hooks: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        let events = hooks["hooks"].as_object().unwrap();
        assert_eq!(events.len(), 6);
        for groups in events.values() {
            let hook = &groups[0]["hooks"][0];
            assert_eq!(
                hook["command"],
                r#"'/Users/O'\''Brien Test/node' "$PLUGIN_ROOT/hooks/notify.cjs""#
            );
            assert_eq!(hook["async"], true);
        }
        assert!(hooks["hooks"]["PreToolUse"][0]["matcher"]
            .as_str()
            .unwrap()
            .contains("Bash"));
    }
}
