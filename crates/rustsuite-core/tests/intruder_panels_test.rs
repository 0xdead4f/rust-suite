use rustsuite_core::intruder::*;
use std::collections::BTreeMap;

#[test]
fn the_target_url_gives_the_service() {
    let s = target_service("https://example.com:8443/path");
    assert_eq!((s.host(), s.port(), s.secure()), ("example.com", 8443, true));
    let s = target_service("  HTTP://h/x ");
    assert_eq!((s.host(), s.port(), s.secure()), ("h", 80, false), "the scheme in any case, trimmed");
    let s = target_service("https://h");
    assert_eq!(s.port(), 443, "the scheme's port");
    let s = target_service("h:abc");
    assert_eq!((s.host(), s.port()), ("h", 80), "a port that is not a number keeps the default");
    for url in ["http://[::1]", "http://[::1]:8080"] {
        let s = target_service(url);
        assert_eq!((s.host(), s.url().as_str()), ("[::1]", url), "an IPv6 address with and without a port");
    }
}

#[test]
fn markers_pair_up_into_positions() {
    let t = "a=§1§&b=§2§&c=§";
    assert_eq!(position_count(t), 2, "an unpaired marker is no position");
    assert_eq!(strip_markers(t), "a=1&b=2&c=");
    let r = marked_ranges(t);
    assert_eq!(r.len(), 2);
    assert_eq!(&t[r[0].clone()], "§1§");
    assert_eq!(&t[r[1].clone()], "§2§");
}

#[test]
fn auto_place_marks_every_parameter_value() {
    let req = "POST /a?x=1 HTTP/1.1\r\nHost: h\r\nCookie: c=2\r\nContent-Length: 3\r\n\r\nb=3";
    assert_eq!(auto_place(req, false), "POST /a?x=§1§ HTTP/1.1\r\nHost: h\r\nCookie: c=§2§\r\nContent-Length: 3\r\n\r\nb=§3§");
    assert_eq!(auto_place(req, true), "POST /a?x=1§§ HTTP/1.1\r\nHost: h\r\nCookie: c=2§§\r\nContent-Length: 3\r\n\r\nb=3§§", "appended");
    assert_eq!(auto_place("GET /?q=§old§ HTTP/1.1\r\n\r\n", false), "GET /?q=§old§ HTTP/1.1\r\n\r\n", "the old markers go first");
}

#[test]
fn custom_lists_are_the_visible_files_without_their_ending() {
    let dir = std::env::temp_dir().join(format!("intruder-lists-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["b.txt", "a.lst", ".hidden", "c"] {
        std::fs::write(dir.join(f), "x\n").unwrap();
    }
    let names: Vec<String> = custom_lists(&dir).into_iter().map(|(_, n)| n).collect();
    assert_eq!(names, ["a", "b", "c"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn an_extract_rule_reads_as_one_line() {
    let x = Extract::new("  id ", "id=", "&", "", false, true, 100);
    assert_eq!(extract_row(&x), "id: after \"id=\" up to \"&\"");
    let x = Extract::new("", "", "", "", false, true, 100);
    assert_eq!(describe_extract(&x), "from the start to the end of the line");
    let x = Extract::new(" ", "a", "", "t=(\\d+)", false, true, 100);
    assert_eq!(extract_row(&x), "regex: t=(\\d+)", "a blank name is left out and the regex wins");
}

#[test]
fn a_payload_set_configuration_round_trips() {
    let mut set = PayloadSet::new();
    let mut m = BTreeMap::new();
    for (k, v) in [
        ("type", "2"),
        ("numbers/to", "7"),
        ("numbers/hex", "true"),
        ("list", "2"),
        ("list/0", "a"),
        ("list/1", "b"),
        ("rule", "1"),
        ("rule/0/kind", "Add suffix"),
        ("rule/0/a", "!"),
        ("encode", "false"),
    ] {
        m.insert(k.to_string(), v.to_string());
    }
    payload_set_config(&mut set, &mut Config::In(&m), "");
    assert_eq!(set.selected, 2);
    assert_eq!(set.count(), 7);
    assert_eq!(set.payloads("").last().map(String::as_str), Some("7!"), "numbers, then the suffix rule");
    let mut taken = BTreeMap::new();
    payload_set_config(&mut set, &mut Config::Out(&mut taken), "0/");
    assert_eq!(taken["0/numbers/to"], "7");
    assert_eq!(taken["0/rule/0/kind"], "Add suffix");
    let mut other = PayloadSet::new();
    payload_set_config(&mut other, &mut Config::In(&taken), "0/");
    let mut again = BTreeMap::new();
    payload_set_config(&mut other, &mut Config::Out(&mut again), "0/");
    assert_eq!(again, taken);
    m.insert("type".into(), "99".into());
    payload_set_config(&mut other, &mut Config::In(&m), "");
    assert_eq!(other.selected, 11, "a type out of range is the last");
}

#[test]
fn the_settings_configuration_round_trips() {
    let mut o = OptionsPanel::new();
    o.follow = 2;
    o.pause_list = vec!["down".into()];
    o.extracts.push(Extract::new("n", "a", "b", "", true, false, 100));
    let mut m = BTreeMap::new();
    options_config(&mut o, &mut Config::Out(&mut m));
    let mut back = OptionsPanel::new();
    options_config(&mut back, &mut Config::In(&m));
    assert_eq!(back.engine_options().redirects, "inscope");
    assert_eq!(back.pause_list, ["down"]);
    assert_eq!(back.extracts.len(), 1);
    assert_eq!(extract_row(&back.extracts[0]), "n: after \"a\" up to \"b\"");
    assert_eq!(back.grep_expressions(), o.grep_expressions());
    assert_eq!(back.extract_limit(), 100);
}
