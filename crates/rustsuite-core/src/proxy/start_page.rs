//! The page the proxy serves at `http://rustsuite/`. Nothing in it is fetched from elsewhere, so opening it
//! puts nothing in the proxy history.

use crate::ui::Unbuilt;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

/// Beside the name, and in the browser's tab.
const LOGO: &str = include_str!("../../../../icon/rustsuite.svg");

macro_rules! column {
    ($title:literal, $text:literal, $button:literal, $link:expr) => {
        concat!("<div><h2>", $title, "</h2><p>", $text, "</p>", "<a class=\"btn\" href=\"", $link, "\">", $button, "</a></div>",)
    };
}

const HTML: &str = concat!(
    "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\"><title>RustSuite</title>",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"><link rel=\"icon\" href=\"{logo}\"><style>",
    "*{box-sizing:border-box}html,body{margin:0}",
    "body{font:16px/1.6 system-ui,-apple-system,'Segoe UI',Roboto,Helvetica,Arial,sans-serif;color:#1c2733;background:#F0F5FC;",
    "min-height:100vh;display:flex;flex-direction:column}",
    // The banner.
    ".hero{position:relative;overflow:hidden;background:#0B0B1E;color:#fff;padding:64px 40px 150px;",
    "background-image:radial-gradient(45% 60% at 50% 0%,rgba(206,66,43,.26),transparent 70%)}",
    ".hero svg.lines{position:absolute;inset:0;width:100%;height:100%;pointer-events:none}",
    ".in{position:relative;max-width:1180px;margin:0 auto;display:flex;gap:32px;align-items:flex-start}",
    ".in img{flex:none;width:128px;height:128px;margin-top:-10px}",
    "h1{font-size:88px;line-height:1.1;margin:0;font-weight:800;letter-spacing:-2.5px;white-space:nowrap}h1 span{color:#E5533B}",
    ".lead{font-size:28px;line-height:1.4;color:#E6E6EE;max-width:740px;margin:26px 0 0}",
    ".note{font:15px ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;color:#C9C9D6;margin:22px 0 0}",
    "a.btn{display:inline-block;font-weight:700;color:#fff;background:#CE422B;text-decoration:none;border-radius:3px}",
    "a.btn:hover{background:#B53320}",
    ".cols{flex:1;display:grid;grid-template-columns:repeat(4,1fr);gap:40px;padding:76px 40px 40px}",
    ".cols h2{font-size:21px;margin:0 0 12px;color:#0B0B1E}.cols p{margin:0 0 24px;color:#4A5563;min-height:78px}",
    ".cols a.btn{font-size:15px;padding:11px 20px}",
    "footer{text-align:center;padding:26px 40px 22px;font-size:13px}footer a{color:#1c2733}",
    "footer h3{font-size:15px;margin:0 0 8px}.steps{white-space:pre-wrap;text-align:left;max-width:860px;margin:0 auto 12px}",
    "@media(max-width:1300px){.in img{width:88px;height:88px}h1{font-size:56px;letter-spacing:-1.5px;white-space:normal}.lead{font-size:22px}.cols{grid-template-columns:repeat(2,1fr)}.cols p{min-height:0}}",
    "@media(max-width:640px){.in{flex-direction:column}h1{font-size:44px}.cols{grid-template-columns:1fr}}",
    "</style></head><body>",
    "<div class=\"hero\">",
    "<svg class=\"lines\" viewBox=\"0 0 1900 620\" preserveAspectRatio=\"xMidYMid slice\" fill=\"none\" stroke=\"#E5533B\" stroke-opacity=\".13\" stroke-width=\"2\">",
    "<path d=\"M-40 560 L420 40 L900 40\"/><path d=\"M300 620 L640 250 L1500 250 L1500 620\"/><path d=\"M1180 620 L1620 90 L1960 90\"/><path d=\"M1700 300 L1960 20\"/></svg>",
    "<div class=\"in\"><img src=\"{logo}\" alt=\"\"><div>",
    "<h1>RustSuite, <span>open source.</span></h1>",
    "<p class=\"lead\">A toolkit for web security testing, free for everyone: proxy, repeater, intruder and target in one application.</p>",
    "<p class=\"note\">Free to use, study and change.</p>",
    "</div></div></div>",
    "<div class=\"cols\">",
    column!(
        "Documentation",
        "Learn what each tool does and how to use it, with the guide that is kept up to date with every release.",
        "Read the documentation",
        concat!("{home}", "#readme")
    ),
    column!("Latest release", "See what is new in RustSuite and download the newest version for your machine.", "Get the latest release", concat!("{home}", "/releases/latest")),
    column!("Report a problem", "Found a fault, or missing something you need? Tell us about it and follow its progress.", "Open an issue", concat!("{home}", "/issues")),
    column!("Source code", "RustSuite is developed in the open. Read the code, build it yourself, or help to improve it.", "View the source", "{home}"),
    "</div>",
    "<footer><h3>Trust the RustSuite CA certificate</h3><p class=\"steps\">{steps}</p>",
    "<a href=\"/cert/download\">rustsuite-ca.der</a> &middot; <a href=\"/cert/pem\">rustsuite-ca.pem</a></footer>",
    "</body></html>",
);

const MAC: &str = "1. Download rustsuite-ca.der from http://rustsuite/ and open it. Keychain Access adds it to the login keychain.
2. Double-click \"RustSuite Proxy CA\" and open Trust.
3. Set \"When using this certificate\" to Always Trust, then close the window. macOS asks for your password.

Safari and Chrome use this trust. Firefox keeps its own list: go to Settings > Privacy & Security > Certificates > View Certificates > \
Authorities > Import, then tick \"Trust this CA to identify websites\".";

const WINDOWS: &str = "1. Download rustsuite-ca.der from http://rustsuite/ and open it.
2. Click Install Certificate and choose Current User.
3. Choose Place all certificates in the following store > Browse > Trusted Root Certification Authorities.
4. Confirm the security warning.

Edge and Chrome use this store. From a terminal, the same is: certutil -user -addstore Root rustsuite-ca.der
For Firefox, import the file under Settings > Privacy & Security > Certificates > View Certificates > Authorities, or set \
security.enterprise_roots.enabled to true.";

const LINUX: &str = "Download rustsuite-ca.der from http://rustsuite/, then:

- Chrome and Chromium read their own NSS database. Import the file as a trusted authority under Settings > Privacy and security > \
Security > Manage certificates, or run (from libnss3-tools or nss-tools):
  certutil -d sql:$HOME/.pki/nssdb -A -t \"C,,\" -n RustSuite -i rustsuite-ca.der
- Firefox: Settings > Privacy & Security > Certificates > View Certificates > Authorities > Import, then tick \"Trust this CA to \
identify websites\".
- Snap and Flatpak browsers keep their own databases. Import the file through the browser's own settings.
- Command-line tools take rustsuite-ca.pem, from the same page:
  Debian/Ubuntu: sudo cp rustsuite-ca.pem /usr/local/share/ca-certificates/rustsuite-ca.crt && sudo update-ca-certificates
  Fedora/RHEL: sudo cp rustsuite-ca.pem /etc/pki/ca-trust/source/anchors/ && sudo update-ca-trust
  Arch/openSUSE: sudo trust anchor rustsuite-ca.pem";

pub struct StartPage;

impl StartPage {
    /// Java `html(port, caPem)`, whose arguments the page never used: the same page for
    /// every listener and certificate. The steps are for the OS RustSuite runs on.
    pub fn html() -> String {
        let steps = Self::trust_steps(std::env::consts::OS).replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
        let logo = format!("data:image/svg+xml;base64,{}", STANDARD.encode(LOGO));
        HTML.replace("{logo}", &logo).replace("{home}", Unbuilt::PROJECT_URL).replace("{steps}", &steps)
    }

    /// How the browsers of `os` (as `std::env::consts::OS` names it) come to trust RustSuite's CA;
    /// RustSuite's own browser trusts it already.
    pub fn trust_steps(os: &str) -> String {
        let steps = match os {
            "macos" => MAC,
            "windows" => WINDOWS,
            _ => LINUX,
        };
        format!("{steps}\n\nThe browser RustSuite opens (Open browser) trusts the CA already: it needs none of this.")
    }
}
