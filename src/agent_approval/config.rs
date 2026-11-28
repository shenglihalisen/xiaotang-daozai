//! 审批端点的地址：配置目录里的 `agent-approval.json`。
//!
//! 装进 Claude Code 和 Codex 的钩子带着这里的端口与令牌，所以两者重启后都不变；
//! 只有保存的端口被别的程序占用时才会换一个。

use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

pub(crate) const CONFIG_FILE_NAME: &str = "agent-approval.json";
/// 先用这个；被占用时由系统挑一个空闲端口。
pub(crate) const PREFERRED_PORT: u16 = 47833;
const TOKEN_BYTES: usize = 32;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ApprovalConfig {
    #[serde(default = "preferred_port")]
    pub port: u16,
    #[serde(default)]
    pub token: String,
}

fn preferred_port() -> u16 {
    PREFERRED_PORT
}

impl Default for ApprovalConfig {
    fn default() -> Self {
        Self {
            port: PREFERRED_PORT,
            token: String::new(),
        }
    }
}

/// 读配置；文件缺失或损坏时用默认值。令牌缺失或格式不对就换一个新的，
/// `changed` 告诉调用方要落盘。
pub(crate) fn load_config(path: &Path) -> Result<(ApprovalConfig, bool), String> {
    let mut config = fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str::<ApprovalConfig>(text.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default();
    let mut changed = false;
    if !is_valid_token(&config.token) {
        config.token = generate_token()?;
        changed = true;
    }
    if config.port == 0 {
        config.port = PREFERRED_PORT;
        changed = true;
    }
    Ok((config, changed))
}

pub(crate) fn save_config(path: &Path, config: &ApprovalConfig) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|error| format!("无法创建 {}：{error}", dir.display()))?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|error| error.to_string())?;
    fs::write(path, text).map_err(|error| format!("无法写入 {}：{error}", path.display()))
}

fn generate_token() -> Result<String, String> {
    let rng = ring::rand::SystemRandom::new();
    let mut bytes = [0u8; TOKEN_BYTES];
    ring::rand::SecureRandom::fill(&rng, &mut bytes).map_err(|_| "无法生成访问令牌。".to_string())?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

pub(crate) fn is_valid_token(token: &str) -> bool {
    token.len() == TOKEN_BYTES * 2 && token.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_gives_a_port_and_a_fresh_token() {
        let dir = std::env::temp_dir().join(format!("daozai-approval-config-{}", std::process::id()));
        let path = dir.join("absent.json");
        let (config, changed) = load_config(&path).expect("读配置");
        assert_eq!(config.port, PREFERRED_PORT);
        assert!(is_valid_token(&config.token), "令牌应为 64 位十六进制");
        assert!(changed, "新令牌需要落盘");
    }

    #[test]
    fn a_saved_token_is_kept() {
        let dir = std::env::temp_dir().join(format!("daozai-approval-keep-{}", std::process::id()));
        let path = dir.join(CONFIG_FILE_NAME);
        let saved = ApprovalConfig { port: 50123, token: "a".repeat(64) };
        save_config(&path, &saved).expect("写配置");
        let (config, changed) = load_config(&path).expect("读配置");
        assert_eq!(config, saved);
        assert!(!changed);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_malformed_token_is_replaced() {
        let dir = std::env::temp_dir().join(format!("daozai-approval-bad-{}", std::process::id()));
        let path = dir.join(CONFIG_FILE_NAME);
        fs::create_dir_all(&dir).expect("建目录");
        fs::write(&path, r#"{"port":47900,"token":"short"}"#).expect("写坏配置");
        let (config, changed) = load_config(&path).expect("读配置");
        assert_eq!(config.port, 47900, "端口保留");
        assert!(is_valid_token(&config.token));
        assert!(changed);
        let _ = fs::remove_dir_all(&dir);
    }
}
