//! 免密钥的翻译通道：Google 的公开网页接口与 MyMemory。
//!
//! 两个都不用账号；国内直连通常打不通 Google，所以有代理就先用代理、再回落直连，
//! 两条路都失败才报错，并把每个服务的原因都带上，方便判断是网络还是服务的事。

use std::time::Duration;
use url::Url;

const GOOGLE_ENDPOINT: &str = "https://translate.googleapis.com/translate_a/single";
const MYMEMORY_ENDPOINT: &str = "https://api.mymemory.translated.net/get";
/// MyMemory 单次查询上限 500 字符，长文切成小块。
const MYMEMORY_CHUNK: usize = 480;
const MAX_BODY: u64 = 1024 * 1024;

/// 译文，以及是谁翻的、走的哪条路。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub service: &'static str,
    pub route: &'static str,
}

/// 把 `text` 翻成 `target`（"en" 或 "zh"）。
pub fn translate(text: &str, target: &str) -> Result<Outcome, String> {
    let text = text.trim();
    if text.is_empty() {
        return Err("没有要翻译的文字。".to_string());
    }
    if text.chars().count() > super::direction::MAX_CHARS {
        return Err(format!("一次最多 {} 个字符。", super::direction::MAX_CHARS));
    }

    let proxy = network_proxy();
    // 有代理时先走代理（国内直连 Google 基本不通），再回落直连。
    let mut routes: Vec<(&'static str, Option<&str>)> = Vec::new();
    if let Some(proxy) = proxy.as_deref() {
        routes.push(("proxy", Some(proxy)));
    }
    routes.push(("direct", None));

    let mut problems: Vec<String> = Vec::new();
    for &(route, proxy) in &routes {
        for service in ["Google", "MyMemory"] {
            let result = match service {
                "Google" => google(&agent(proxy), text, target),
                _ => mymemory(&agent(proxy), text, target),
            };
            match result {
                Ok(text) => return Ok(Outcome { text, service, route }),
                Err(error) => problems.push(format!("{service}（{}）{error}", if route == "proxy" { "代理" } else { "直连" })),
            }
            // 换服务时不必把两条路都试满：同一服务换路已在下一轮。
            if route == "direct" && problems.len() >= 4 {
                break;
            }
        }
    }
    Err(format!("翻译没成功：{}", problems.join("；")))
}

fn agent(proxy: Option<&str>) -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .timeout_connect(Duration::from_secs(4))
        .timeout(Duration::from_secs(15));
    if let Some(proxy) = proxy.and_then(|value| ureq::Proxy::new(value).ok()) {
        builder = builder.proxy(proxy);
    }
    builder.build()
}

/// 与天气、额度同款的代理选择：环境变量优先，其次系统代理。
fn network_proxy() -> Option<String> {
    ["HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .or_else(|| crate::quota::system_proxy())
}

fn google(agent: &ureq::Agent, text: &str, target: &str) -> Result<String, String> {
    let target = if target == "en" { "en" } else { "zh-CN" };
    let url = Url::parse_with_params(GOOGLE_ENDPOINT, [("client", "gtx"), ("sl", "auto"), ("tl", target), ("dt", "t")])
        .map_err(|error| error.to_string())?;
    // 正文放在表单体里：长文本塞进查询串会被截断或拒绝。
    let body = Url::parse_with_params("http://localhost/", [("q", text)])
        .map_err(|error| error.to_string())?
        .query()
        .unwrap_or_default()
        .to_string();
    let response = agent
        .post(url.as_str())
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_string(&body)
        .map_err(|error| describe("Google", &error))?;
    parse_google(&read_json(response)?)
}

/// 返回体是 `[[["译文","原文",…], …], …]`，一句一条。
fn parse_google(value: &serde_json::Value) -> Result<String, String> {
    let output: String = value
        .get(0)
        .and_then(|segments| segments.as_array())
        .map(|segments| segments.iter().filter_map(|segment| segment.get(0)?.as_str()).collect())
        .unwrap_or_default();
    let output = output.trim();
    if output.is_empty() {
        return Err("没有返回译文。".to_string());
    }
    Ok(output.to_string())
}

fn mymemory(agent: &ureq::Agent, text: &str, target: &str) -> Result<String, String> {
    if text.trim().is_empty() {
        return Ok(text.to_string());
    }
    // MyMemory 要指明源语言：取目标以外的那一个。
    let pair = if target == "en" { "zh-CN|en" } else { "en|zh-CN" };
    let mut output = String::new();
    for piece in split_chunks(text, MYMEMORY_CHUNK) {
        let url = Url::parse_with_params(MYMEMORY_ENDPOINT, [("q", piece.as_str()), ("langpair", pair)])
            .map_err(|error| error.to_string())?;
        let response = agent.get(url.as_str()).call().map_err(|error| describe("MyMemory", &error))?;
        output.push_str(&parse_mymemory(&read_json(response)?)?);
    }
    let output = output.trim().to_string();
    if output.is_empty() {
        return Err("没有返回译文。".to_string());
    }
    Ok(output)
}

fn parse_mymemory(value: &serde_json::Value) -> Result<String, String> {
    if let Some(message) = value.get("responseStatus").and_then(|status| status.as_i64()) {
        // 200 是正常；其余把服务给的说明带回去。
        if message != 200 {
            let detail = value
                .get("responseDetails")
                .and_then(|detail| detail.as_str())
                .unwrap_or("请求被拒绝");
            return Err(detail.to_string());
        }
    }
    value
        .get("responseData")
        .and_then(|data| data.get("translatedText"))
        .and_then(|text| text.as_str())
        .map(|text| text.to_string())
        .ok_or_else(|| "没有返回译文。".to_string())
}

/// 切块时尽量落在空格或标点上，别把一个词劈开。
fn split_chunks(text: &str, limit: usize) -> Vec<String> {
    if text.chars().count() <= limit {
        return vec![text.to_string()];
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in text.chars() {
        if current.chars().count() >= limit {
            // 往回找个断点：空格、换行、中文标点。
            let cut = current
                .char_indices()
                .rev()
                .find(|(index, ch)| *index > 0 && matches!(ch, ' ' | '\n' | '\t' | '，' | '。' | ',' | '.'))
                .map(|(index, ch)| index + ch.len_utf8())
                .unwrap_or(current.len());
            let rest = current.split_off(cut);
            if !current.trim().is_empty() {
                chunks.push(current.trim().to_string());
            }
            current = rest;
        }
        current.push(ch);
    }
    if !current.trim().is_empty() {
        chunks.push(current.trim().to_string());
    }
    chunks
}

/// 读回 JSON，最多读 1 MiB（`Box<dyn Read>` 上要显式调 `Read::take`）。
fn read_json(response: ureq::Response) -> Result<serde_json::Value, String> {
    let reader = std::io::Read::take(response.into_reader(), MAX_BODY);
    serde_json::from_reader(reader).map_err(|error| format!("结果读不出来：{error}"))
}

fn describe(service: &str, error: &ureq::Error) -> String {
    match error {
        ureq::Error::Status(code, _) => format!("返回 HTTP {code}，可能请求过于频繁"),
        ureq::Error::Transport(inner) => format!("连不上：{inner}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_google_answer_is_joined_from_its_sentences() {
        let value = json!([[["你好。", "Hello."], ["再见。", "Bye."]], null, "en"]);
        assert_eq!(parse_google(&value).unwrap(), "你好。再见。");
        assert!(parse_google(&json!([[[]]])).is_err());
    }

    #[test]
    fn a_mymemory_answer_is_read_or_explained() {
        let ok = json!({ "responseStatus": 200, "responseData": { "translatedText": "你好" } });
        assert_eq!(parse_mymemory(&ok).unwrap(), "你好");
        let refused = json!({ "responseStatus": 403, "responseDetails": "MYMEMORY WARNING: YOU USED ALL AVAILABLE FREE TRANSLATIONS" });
        assert!(parse_mymemory(&refused).unwrap_err().contains("MYMEMORY WARNING"));
    }

    #[test]
    fn a_short_text_is_one_chunk() {
        assert_eq!(split_chunks("hello", 480), vec!["hello".to_string()]);
    }

    #[test]
    fn a_long_text_is_cut_without_losing_characters() {
        let text = "这是一个很长的句子，用来测试切块。".repeat(60);
        let chunks = split_chunks(&text, 50);
        assert!(chunks.len() > 1, "长文应被切开");
        assert!(chunks.iter().all(|chunk| chunk.chars().count() <= 60), "每块不该超过上限太多");
        let rejoined: String = chunks.join("");
        assert_eq!(rejoined.chars().filter(|ch| !ch.is_whitespace()).count(),
            text.chars().filter(|ch| !ch.is_whitespace()).count(),
            "切块不能丢字");
    }

    #[test]
    fn an_empty_text_is_refused_before_any_request() {
        assert!(translate("   ", "en").unwrap_err().contains("没有要翻译"));
    }

    #[test]
    fn too_long_a_text_is_refused_before_any_request() {
        let text = "a".repeat(super::super::direction::MAX_CHARS + 1);
        assert!(translate(&text, "en").unwrap_err().contains("最多"));
    }
}
