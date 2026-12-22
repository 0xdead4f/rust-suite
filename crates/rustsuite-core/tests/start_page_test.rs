use rustsuite_core::proxy::StartPage;
use rustsuite_core::ui::Unbuilt;

#[test]
fn it_is_a_banner_four_columns_that_each_lead_somewhere_and_the_certificate_at_the_foot() {
    let html = StartPage::html();
    assert!(html.contains("<h1>RustSuite, <span>open source.</span></h1>"), "the name in the banner");
    assert_eq!(html.matches("<h2>").count(), 4, "four columns");
    assert_eq!(html.matches("class=\"btn\"").count(), 4, "one button in each column");
    assert!(html.contains(&format!("href=\"{}/issues\"", Unbuilt::PROJECT_URL)), "the links lead to the project");
    assert!(html.contains("href=\"/cert/download\""), "the certificate link other browsers use");
    assert!(!html.contains("<form") && !html.contains("<input") && !html.contains("<script"), "nothing to fill in or run");
    assert_eq!(html.matches("\"data:image/svg+xml;base64,PHN2Zy").count(), 2, "the logo beside the name and in the browser's tab");
}

#[test]
fn it_loads_nothing_from_anywhere_else() {
    let html = StartPage::html();
    assert!(
        !html.contains("src=\"http") && !html.contains("url(http") && html.matches("<link").count() == html.matches("<link rel=\"icon\" href=\"data:").count(),
        "no outside image, script, style or font: opening it adds nothing to the proxy history"
    );
}

#[test]
fn it_shows_how_the_browsers_of_this_os_come_to_trust_the_certificate() {
    let html = StartPage::html();
    assert!(html.contains("href=\"/cert/pem\""), "the certificate as PEM too");
    let first = StartPage::trust_steps(std::env::consts::OS).lines().next().unwrap_or_default().to_string();
    assert!(html.contains(&first), "{first}");
    assert!(html.contains("Settings &gt; Privacy") && !html.contains("Settings > Privacy"), "the steps as text, not markup");
    assert!(StartPage::trust_steps("macos").contains("Set \"When using this certificate\" to Always Trust"));
    assert!(StartPage::trust_steps("windows").contains("certutil -user -addstore Root rustsuite-ca.der"));
    let linux = StartPage::trust_steps("linux");
    assert!(linux.contains("certutil -d sql:$HOME/.pki/nssdb") && linux.contains("sudo trust anchor rustsuite-ca.pem"), "{linux}");
    for os in ["macos", "windows", "linux"] {
        assert!(StartPage::trust_steps(os).ends_with("trusts the CA already: it needs none of this."), "{os}: RustSuite's own browser");
    }
}
