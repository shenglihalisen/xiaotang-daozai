//! 配置的导出与导入：换机器、重装、手贱改坏之后能回来。
//!
//! 只打包「设置和配置」，**不打包凭据**：邮箱授权码、AI 密钥、日历密码、审批令牌都在
//! Windows 凭据管理器或各自的加密文件里，导出到别处反而危险。换机后重新输入一遍即可。
//!
//! 导入前会先把现有配置复制到 `backups/import-<时间戳>/`，所以导入失败或导入后不满意都能退回去。

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

/// 会进备份的文件（都在配置目录下，扁平结构）。
/// 刻意不包含：`ai-quota.json`（含密钥）、`clipboard.json`（剪贴板历史）、
/// `credentials/`、`agent-approval.json`（含审批令牌）、`browser-login/`。
pub const INCLUDED: &[&str] = &[
    "settings.txt",
    "settings-window.json",
    "notification-apps.json",
    "mail-accounts.json",
    "mail-local-state.json",
    "calendar.json",
    "local-calendar.json",
    "music-compat.json",
    "shelf.txt",
    "shelf-hidden.txt",
];

const MANIFEST: &str = "manifest.json";
const FORMAT: &str = "daozai-backup";

/// 备份结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub path: PathBuf,
    pub files: usize,
    pub bytes: u64,
    /// 没找到、因而没打包进去的项。
    pub missing: Vec<String>,
}

/// 默认导出目录：`<配置目录>/exports`。
pub fn export_dir() -> PathBuf {
    crate::model::config_dir().join("exports")
}

/// 导出到自动命名的文件，返回它的路径。
pub fn export_default() -> Result<Summary, String> {
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let path = export_dir().join(format!("daozai-backup-{stamp}.zip"));
    export_to(&path)
}

/// 导出到指定文件。
pub fn export_to(path: &Path) -> Result<Summary, String> {
    let root = crate::model::config_dir();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| format!("无法创建 {}：{error}", parent.display()))?;
    }
    let file = fs::File::create(path).map_err(|error| format!("无法写入 {}：{error}", path.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let mut missing = Vec::new();
    let mut files = 0usize;

    let manifest = serde_json::json!({
        "format": FORMAT,
        "version": env!("CARGO_PKG_VERSION"),
        "exportedAt": chrono::Local::now().to_rfc3339(),
        "excludes": ["凭据", "AI 密钥", "剪贴板历史", "审批令牌"],
    });
    write_entry(&mut zip, options, MANIFEST, manifest.to_string().as_bytes())?;
    files += 1;

    for name in INCLUDED {
        let source = root.join(name);
        match fs::read(&source) {
            Ok(bytes) => {
                write_entry(&mut zip, options, name, &bytes)?;
                files += 1;
            }
            Err(_) => missing.push((*name).to_string()),
        }
    }

    zip.finish().map_err(|error| format!("收尾失败：{error}"))?;
    let bytes = fs::metadata(path).map(|meta| meta.len()).unwrap_or(0);
    Ok(Summary { path: path.to_path_buf(), files, bytes, missing })
}

fn write_entry(zip: &mut ZipWriter<fs::File>, options: SimpleFileOptions, name: &str, body: &[u8]) -> Result<(), String> {
    zip.start_file(name, options).map_err(|error| format!("写入 {name} 失败：{error}"))?;
    zip.write_all(body).map_err(|error| format!("写入 {name} 失败：{error}"))
}

/// 从备份恢复。只认 [`INCLUDED`] 里的文件，别的一律忽略；
/// 覆盖前先把现有配置复制一份到 `backups/import-<时间戳>/`。
pub fn import_from(path: &Path) -> Result<Summary, String> {
    let file = fs::File::open(path).map_err(|error| format!("打不开 {}：{error}", path.display()))?;
    let mut archive = ZipArchive::new(file).map_err(|error| format!("不是有效的 ZIP：{error}"))?;

    let manifest = read_manifest(&mut archive)?;
    let format = manifest.get("format").and_then(|value| value.as_str()).unwrap_or_default();
    if format != FORMAT {
        return Err("这不是岛仔导出的备份。".to_string());
    }

    let root = crate::model::config_dir();
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let backup = root.join("backups").join(format!("import-{stamp}"));
    let mut restored = 0usize;
    let mut skipped = Vec::new();

    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(|error| format!("读取第 {index} 项失败：{error}"))?;
        let raw = match entry.name() {
            Ok(name) => name.to_string(),
            Err(_) => {
                skipped.push(format!("#{index}"));
                continue;
            }
        };
        if raw == MANIFEST {
            continue;
        }
        // 只收平铺的白名单文件：带目录、`..` 或不在名单里的一概忽略。
        if raw.contains('/') || raw.contains('\\') || raw.contains("..") || !INCLUDED.contains(&raw.as_str()) {
            skipped.push(raw);
            continue;
        }
        let mut bytes = Vec::new();
        entry.read_to_end(&mut bytes).map_err(|error| format!("读取 {raw} 失败：{error}"))?;
        let target = root.join(&raw);
        // 覆盖前留一份原文件。
        if target.exists() {
            fs::create_dir_all(&backup).map_err(|error| format!("无法创建 {}：{error}", backup.display()))?;
            let _ = fs::copy(&target, backup.join(&raw));
        }
        crate::model::atomic_write(&target, &bytes).map_err(|error| format!("写入 {raw} 失败：{error}"))?;
        restored += 1;
    }

    if restored == 0 {
        return Err("备份里没有可恢复的配置。".to_string());
    }
    Ok(Summary { path: path.to_path_buf(), files: restored, bytes: 0, missing: skipped })
}

fn read_manifest(archive: &mut ZipArchive<fs::File>) -> Result<serde_json::Value, String> {
    let mut entry = archive
        .by_name(MANIFEST)
        .map_err(|_| "备份里缺少 manifest.json。".to_string())?;
    let mut text = String::new();
    entry.read_to_string(&mut text).map_err(|error| format!("读取 manifest 失败：{error}"))?;
    serde_json::from_str(&text).map_err(|error| format!("manifest 格式不对：{error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// 这些用例会改 `DAOZAI_DATA_DIR`，串行跑（CI 本来就是 --test-threads=1）。
    static ENV: Mutex<()> = Mutex::new(());

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp(name: &str) -> TempDir {
        let dir = std::env::temp_dir().join(format!("daozai-backup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("建目录");
        std::env::set_var("DAOZAI_DATA_DIR", &dir);
        TempDir(dir)
    }

    fn write(name: &str, body: &str) {
        fs::write(crate::model::config_dir().join(name), body).expect("写文件");
    }

    fn read(name: &str) -> String {
        fs::read_to_string(crate::model::config_dir().join(name)).expect("读文件")
    }

    #[test]
    fn an_export_carries_settings_and_reports_what_was_missing() {
        let _guard = ENV.lock().unwrap_or_else(|error| error.into_inner());
        let dir = temp("export");
        write("settings.txt", "pet=1\n");
        let summary = export_to(&dir.0.join("out.zip")).expect("导出");
        assert_eq!(summary.files, 2, "manifest + settings.txt");
        assert!(summary.missing.contains(&"mail-accounts.json".to_string()));
        assert!(summary.bytes > 0);
    }

    #[test]
    fn a_backup_restores_the_files_it_holds() {
        let _guard = ENV.lock().unwrap_or_else(|error| error.into_inner());
        let dir = temp("restore");
        write("settings.txt", "pet=1\n");
        write("mail-accounts.json", "[]");
        let archive = dir.0.join("out.zip");
        export_to(&archive).expect("导出");

        write("settings.txt", "pet=0\n");
        write("mail-accounts.json", "[{\"changed\":true}]");
        let summary = import_from(&archive).expect("导入");
        assert_eq!(summary.files, 2);
        assert_eq!(read("settings.txt"), "pet=1\n", "设置被恢复");
        assert_eq!(read("mail-accounts.json"), "[]");

        // 原文件留了底，能退回去。
        let backups = fs::read_dir(crate::model::config_dir().join("backups")).expect("备份目录");
        assert!(backups.count() >= 1, "导入前应留一份原文件");
    }

    #[test]
    fn a_zip_that_is_not_ours_is_refused() {
        let _guard = ENV.lock().unwrap_or_else(|error| error.into_inner());
        let dir = temp("foreign");
        let path = dir.0.join("other.zip");
        let file = fs::File::create(&path).expect("建文件");
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file(MANIFEST, options).expect("写 manifest");
        zip.write_all(br#"{"format":"someone-else"}"#).expect("写内容");
        zip.finish().expect("收尾");
        assert!(import_from(&path).unwrap_err().contains("不是岛仔导出的备份"));
    }

    #[test]
    fn paths_outside_the_whitelist_are_ignored() {
        let _guard = ENV.lock().unwrap_or_else(|error| error.into_inner());
        let dir = temp("slip");
        let path = dir.0.join("slip.zip");
        let file = fs::File::create(&path).expect("建文件");
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file(MANIFEST, options).expect("manifest");
        zip.write_all(format!(r#"{{"format":"{FORMAT}"}}"#).as_bytes()).expect("manifest");
        zip.start_file("settings.txt", options).expect("白名单项");
        zip.write_all(b"pet=1\n").expect("内容");
        zip.start_file("../evil.txt", options).expect("越界项");
        zip.write_all(b"nope").expect("内容");
        zip.start_file("credentials/token", options).expect("凭据项");
        zip.write_all(b"nope").expect("内容");
        zip.finish().expect("收尾");

        let summary = import_from(&path).expect("导入");
        assert_eq!(summary.files, 1, "只恢复 settings.txt");
        assert!(summary.missing.iter().any(|name| name.contains("evil")));
        assert!(!crate::model::config_dir().join("credentials").join("token").exists());
    }

    #[test]
    fn the_export_never_includes_credentials() {
        for name in INCLUDED {
            assert!(!name.contains("credentials"), "{name} 不该进备份");
            assert_ne!(*name, "agent-approval.json", "审批令牌不进备份");
            assert_ne!(*name, "ai-quota.json", "密钥不进备份");
            assert_ne!(*name, "clipboard.json", "剪贴板历史不进备份");
        }
    }
}
