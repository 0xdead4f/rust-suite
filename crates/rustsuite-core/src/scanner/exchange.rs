//! One request and its response as the rules and the crawler read them. What takes work is done once, when first asked for.

use std::cell::OnceCell;

use super::Html;
use crate::core::{HttpClient, HttpMessage, HttpService, LogEntry, rooted, split_url};
use crate::ui::TextCharset;

pub struct Exchange {
    pub service: HttpService,
    pub request: HttpMessage,
    /// As it came, its body perhaps still compressed: [`body`](Self::body) has the text.
    pub response: HttpMessage,
    url: String,
    request_head: OnceCell<String>,
    request_body: OnceCell<String>,
    response_head: OnceCell<String>,
    body: OnceCell<String>,
    html: OnceCell<Html>,
}

impl Exchange {
    pub fn new(service: HttpService, request: HttpMessage, response: HttpMessage) -> Self {
        let target = request.request_target();
        let url = if split_url(&target).is_some() { target } else { format!("{}{}", service.url(), rooted(&target)) };
        Exchange {
            service,
            request,
            response,
            url,
            request_head: OnceCell::new(),
            request_body: OnceCell::new(),
            response_head: OnceCell::new(),
            body: OnceCell::new(),
            html: OnceCell::new(),
        }
    }

    /// The request as it was sent and the response as the server gave it, whatever was made of it on its way. `None` for one
    /// that has no response.
    pub fn of(e: &LogEntry) -> Option<Self> {
        let response = e.original_response().or_else(|| e.response())?;
        Some(Self::new(e.service().clone(), e.request()?.copy(), response.copy()))
    }

    /// The whole address, with the query, written as the request has it.
    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn host(&self) -> &str {
        self.service.host()
    }

    pub fn is_https(&self) -> bool {
        self.service.secure()
    }

    /// Without the query, still escaped; at least `/`.
    pub fn path(&self) -> String {
        rooted(&self.request.path())
    }

    /// The first line and the headers.
    pub fn request_head(&self) -> &str {
        self.request_head.get_or_init(|| self.request.header_text())
    }

    /// Decoded from its charset.
    pub fn request_body(&self) -> &str {
        self.request_body.get_or_init(|| TextCharset::body_text(&self.request))
    }

    /// The status line and the headers.
    pub fn response_head(&self) -> &str {
        self.response_head.get_or_init(|| self.response.header_text())
    }

    /// Of the response, unpacked and decoded from its charset.
    pub fn body(&self) -> &str {
        self.body.get_or_init(|| TextCharset::body_text(&self.unpacked()))
    }

    /// The response with its body unpacked.
    pub fn unpacked(&self) -> HttpMessage {
        let mut response = self.response.copy();
        HttpClient::unpack(&mut response);
        response
    }

    /// The body of the response as HTML, whatever its type says.
    pub fn html(&self) -> &Html {
        self.html.get_or_init(|| Html::new(self.body()))
    }

    /// The first header of the response with this name.
    pub fn header(&self, name: &str) -> Option<String> {
        self.response.header(name)
    }

    /// The values of every header of the response with this name.
    pub fn headers(&self, name: &str) -> Vec<String> {
        self.response.headers(name)
    }

    /// 0 when the response has none.
    pub fn status(&self) -> i32 {
        self.response.status_code()
    }

    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status())
    }

    pub fn is_redirect(&self) -> bool {
        (300..400).contains(&self.status())
    }

    pub fn is_client_error(&self) -> bool {
        (400..500).contains(&self.status())
    }

    pub fn is_server_error(&self) -> bool {
        self.status() >= 500
    }

    /// Whether the Content-Type of the response contains one of `parts`, which are in lower case. False without one.
    pub fn has_type(&self, parts: &[&str]) -> bool {
        self.header("Content-Type").is_some_and(|t| contains_any(&t.to_lowercase(), parts))
    }

    pub fn is_text(&self) -> bool {
        self.has_type(&["text", "html", "javascript", "json", "xml"])
    }

    pub fn is_html(&self) -> bool {
        self.has_type(&["html"])
    }

    pub fn is_xml(&self) -> bool {
        self.has_type(&["xml"])
    }

    pub fn is_json(&self) -> bool {
        self.has_type(&["json"])
    }

    /// By its type or by the end of its path, as the next three.
    pub fn is_javascript(&self) -> bool {
        self.has_type(&["javascript"]) || self.path_ends(&[".js", ".jsx"])
    }

    pub fn is_css(&self) -> bool {
        self.has_type(&["css"]) || self.path_ends(&[".css"])
    }

    pub fn is_image(&self) -> bool {
        self.has_type(&["image"]) || self.path_ends(&[".bmp", ".ico", ".jpg", ".jpeg", ".gif", ".tiff", ".tif", ".png", ".svg"])
    }

    pub fn is_font(&self) -> bool {
        self.has_type(&["font"]) || self.path_ends(&[".ttf", ".woff", ".woff2", ".otf"])
    }

    /// Whether the path ends in one of `ends`, which are in lower case.
    pub fn path_ends(&self, ends: &[&str]) -> bool {
        let path = self.path().to_lowercase();
        ends.iter().any(|end| path.ends_with(end))
    }
}

fn contains_any(text: &str, parts: &[&str]) -> bool {
    parts.iter().any(|part| text.contains(part))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_exchange_reads_its_messages() {
        let request = "POST /a%20b/site.CSS?x=1&y=a+b&x=1 HTTP/1.1\r\nHost: x\r\n\r\n";
        let response = "HTTP/1.1 201 Created\r\nContent-Type: Text/HTML; charset=utf-8\r\nSet-Cookie: a=1\r\nset-cookie: b=2\r\n\r\n<p>\u{e9}</p>";
        let e = Exchange::new(HttpService::new("x", 8443, true), HttpMessage::new(request.into()), HttpMessage::new(response.into()));
        assert_eq!((e.url(), e.path().as_str()), ("https://x:8443/a%20b/site.CSS?x=1&y=a+b&x=1", "/a%20b/site.CSS"));
        assert!(e.is_html() && e.is_text() && e.is_css() && !e.is_image() && e.is_success() && !e.is_redirect());
        assert_eq!((e.body(), e.headers("Set-Cookie")), ("<p>\u{e9}</p>", vec!["a=1".to_string(), "b=2".into()]));
    }
}
