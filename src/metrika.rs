use axum::http::{HeaderMap, Uri, header};

const COUNTER_ID: u32 = 114986982;

pub const PUBLIC_CSP: &str = concat!(
    "default-src 'self'; ",
    "script-src 'self' https://mc.yandex.ru https://mc.yandex.com https://yastatic.net; ",
    "style-src 'self' 'unsafe-inline' https://yastatic.net; ",
    "img-src 'self' data: https://mc.yandex.ru https://mc.yandex.com https://mc.webvisor.org https://mc.webvisor.com https://yastatic.net; ",
    "connect-src 'self' https://mc.yandex.ru https://mc.yandex.com https://mc.webvisor.org https://mc.webvisor.com ",
    "wss://mc.yandex.ru wss://mc.yandex.com wss://mc.webvisor.org wss://mc.webvisor.com; ",
    "child-src 'self' blob: https://mc.yandex.ru https://mc.yandex.com https://mc.webvisor.org https://mc.webvisor.com; ",
    "frame-src 'self' blob: https://mc.yandex.ru https://mc.yandex.com https://mc.webvisor.org https://mc.webvisor.com; ",
    "frame-ancestors https://metrika.yandex.ru https://metrica.yandex.ru https://metrika.ya.ru https://metrica.ya.ru https://analytics.yandex.ru; ",
    "font-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'",
);

pub fn public_page(path: &str) -> bool {
    matches!(path, "/" | "/trees")
}

pub fn install(html: &str, headers: &HeaderMap, uri: &Uri) -> String {
    let host = uri.authority().map(|value| value.host()).or_else(|| {
        headers
            .get(header::HOST)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.split(':').next())
    });
    let script =
        format!(r#"<script defer src="/metrika.js" data-counter="{COUNTER_ID}"></script>"#);
    let html = html.replacen("<!-- metrika-script -->", &script, 1);
    if matches!(host, Some("santasec.ru" | "www.santasec.ru")) {
        let pixel = format!(
            r#"<noscript><img src="https://mc.yandex.ru/watch/{COUNTER_ID}" width="1" height="1" style="position:absolute;left:-9999px" alt=""></noscript>"#
        );
        html.replacen("<!-- metrika-pixel -->", &pixel, 1)
    } else {
        html
    }
}
