//! 只够审批端点用的 HTTP/1.1：一个连接一个请求，整段读完再回一个 JSON，然后关连接。
//!
//! 用标准库写，是为了保住这个套接字：用户做决定的时候，服务端要能察觉 agent 那头挂断了
//! （终端里按了 Esc，或者 agent 退出）。

use std::io::{BufRead, Read, Write};

/// 钩子的输入：一条带完整输出的命令，或一个正在写入的文件，都可能很大。
pub(crate) const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_LINE_BYTES: usize = 8 * 1024;
const MAX_HEADERS: usize = 64;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct HttpRequest {
    pub method: String,
    /// 去掉 query 的路径。
    pub path: String,
    /// 名字统一小写。
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// 请求被拒的原因，以及该回什么状态码。
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct HttpError {
    pub status: u16,
    pub message: &'static str,
}

const fn error(status: u16, message: &'static str) -> HttpError {
    HttpError { status, message }
}

pub(crate) fn read_request(reader: &mut impl BufRead) -> Result<HttpRequest, HttpError> {
    let request_line = read_line(reader)?;
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(error(400, "请求行格式不对。"));
    };
    if !version.starts_with("HTTP/1.") {
        return Err(error(505, "只支持 HTTP/1.x。"));
    }
    let path = target.split('?').next().unwrap_or_default().to_string();

    let mut headers = Vec::new();
    loop {
        let line = read_line(reader)?;
        if line.is_empty() {
            break;
        }
        if headers.len() == MAX_HEADERS {
            return Err(error(431, "请求头太多。"));
        }
        let (name, value) = line.split_once(':').ok_or(error(400, "请求头格式不对。"))?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    let mut request = HttpRequest {
        method: method.to_string(),
        path,
        headers,
        body: Vec::new(),
    };

    let chunked = request
        .header("transfer-encoding")
        .is_some_and(|encoding| encoding.to_ascii_lowercase().contains("chunked"));
    request.body = if chunked {
        read_chunked(reader)?
    } else {
        let length = match request.header("content-length") {
            Some(value) => value
                .parse::<usize>()
                .map_err(|_| error(400, "Content-Length 不对。"))?,
            None => 0,
        };
        if length > MAX_BODY_BYTES {
            return Err(error(413, "请求体太大。"));
        }
        let mut body = vec![0; length];
        reader
            .read_exact(&mut body)
            .map_err(|_| error(400, "请求体提前结束。"))?;
        body
    };
    Ok(request)
}

fn read_chunked(reader: &mut impl BufRead) -> Result<Vec<u8>, HttpError> {
    let mut body = Vec::new();
    loop {
        let size_line = read_line(reader)?;
        let size_text = size_line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16).map_err(|_| error(400, "分块长度不对。"))?;
        if size == 0 {
            // 结尾的分块扩展（如果有）以空行结束。
            while !read_line(reader)?.is_empty() {}
            return Ok(body);
        }
        if body.len() + size > MAX_BODY_BYTES {
            return Err(error(413, "请求体太大。"));
        }
        let start = body.len();
        body.resize(start + size, 0);
        reader
            .read_exact(&mut body[start..])
            .map_err(|_| error(400, "分块提前结束。"))?;
        if !read_line(reader)?.is_empty() {
            return Err(error(400, "分块比声明的长。"));
        }
    }
}

/// 一行，去掉 CRLF（或单独的 LF）。
fn read_line(reader: &mut impl BufRead) -> Result<String, HttpError> {
    let mut line = Vec::new();
    let read = reader
        .by_ref()
        .take(MAX_LINE_BYTES as u64 + 1)
        .read_until(b'\n', &mut line)
        .map_err(|_| error(400, "读不到请求。"))?;
    if read == 0 {
        return Err(error(400, "请求提前结束。"));
    }
    if line.len() > MAX_LINE_BYTES || !line.ends_with(b"\n") {
        return Err(error(431, "某一行太长。"));
    }
    line.pop();
    if line.ends_with(b"\r") {
        line.pop();
    }
    String::from_utf8(line).map_err(|_| error(400, "请求不是 UTF-8。"))
}

/// 用 `body` 作为 JSON 回答，然后关连接。
pub(crate) fn write_response(writer: &mut impl Write, status: u16, body: &str) -> std::io::Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        431 => "Request Header Fields Too Large",
        _ => "Error",
    };
    write!(
        writer,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    writer.flush()
}

/// 这个请求能不能进端点：只收本机 agent 的请求，不收网页的（没有 Origin，且 Host 指着这个端口，
/// 这种组合 DNS 重绑定伪造不出来），并且要带上令牌。
pub(crate) fn check_access(request: &HttpRequest, token: &str, port: u16) -> Result<(), HttpError> {
    if request.header("origin").is_some() {
        return Err(error(403, "不接受网页发来的请求。"));
    }
    let host_ok = request.header("host").is_some_and(|host| {
        host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
    });
    if !host_ok {
        return Err(error(403, "Host 不是本机。"));
    }
    let presented = request
        .header("authorization")
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !same_secret(presented.trim().as_bytes(), token.as_bytes()) {
        return Err(error(401, "令牌缺失或不正确。"));
    }
    Ok(())
}

/// 比较耗时不随第一个不同的位置变化。
fn same_secret(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(text: &str) -> HttpRequest {
        let mut reader = std::io::BufReader::new(text.as_bytes());
        read_request(&mut reader).expect("解析请求")
    }

    #[test]
    fn reads_a_post_with_its_body() {
        let request = request("POST /claude/permission-request HTTP/1.1\r\nHost: 127.0.0.1:47833\r\nContent-Length: 2\r\n\r\n{}");
        assert_eq!(request.method, "POST");
        assert_eq!(request.path, "/claude/permission-request");
        assert_eq!(request.body, b"{}");
    }

    #[test]
    fn a_query_string_is_not_part_of_the_path() {
        assert_eq!(request("POST /x?y=1 HTTP/1.1\r\n\r\n").path, "/x");
    }

    #[test]
    fn reads_a_chunked_body() {
        let text = "POST /x HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n";
        assert_eq!(request(text).body, b"abcde");
    }

    #[test]
    fn a_web_page_is_turned_away() {
        let request = request("POST /x HTTP/1.1\r\nHost: 127.0.0.1:1\r\nOrigin: https://evil\r\nAuthorization: Bearer t\r\n\r\n");
        assert_eq!(check_access(&request, "t", 1).unwrap_err().status, 403);
    }

    #[test]
    fn another_host_is_turned_away() {
        let request = request("POST /x HTTP/1.1\r\nHost: evil.example:1\r\nAuthorization: Bearer t\r\n\r\n");
        assert_eq!(check_access(&request, "t", 1).unwrap_err().status, 403);
    }

    #[test]
    fn the_wrong_token_is_turned_away() {
        let request = request("POST /x HTTP/1.1\r\nHost: localhost:1\r\nAuthorization: Bearer other\r\n\r\n");
        assert_eq!(check_access(&request, "t", 1).unwrap_err().status, 401);
        let ok = request("POST /x HTTP/1.1\r\nHost: localhost:1\r\nAuthorization: Bearer t\r\n\r\n");
        assert!(check_access(&ok, "t", 1).is_ok());
    }

    #[test]
    fn an_oversized_body_is_refused_before_reading_it() {
        let text = format!("POST /x HTTP/1.1\r\nContent-Length: {}\r\n\r\n", MAX_BODY_BYTES + 1);
        let mut reader = std::io::BufReader::new(text.as_bytes());
        assert_eq!(read_request(&mut reader).unwrap_err().status, 413);
    }
}
