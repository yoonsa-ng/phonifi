//! Reading what `iw` says: good, cut off, and hostile.

use super::*;

const SCAN: &str = include_str!("../../tests/fixtures/iw-scan.txt");

fn mac(n: u8) -> Mac {
    Mac([0x02, 0x00, 0x5e, 0x00, 0x53, n])
}

fn get(all: &[Network], n: u8) -> &Network {
    all.iter().find(|x| x.bssid.0[5] == n).unwrap_or_else(|| panic!("no {n:x} in {all:?}"))
}

fn one(lines: &str) -> Network {
    let text = format!("BSS 02:00:5e:00:53:60(on wlan0)\n\tfreq: 5180\n\tsignal: -60.00 dBm\n{lines}\n");
    let mut all = read(&text);
    assert_eq!(all.len(), 1, "{all:?}");
    all.remove(0)
}

#[test]
fn a_whole_scan() {
    let all = read(SCAN);
    assert_eq!(all.len(), 10);
    assert!(all.windows(2).all(|w| w[0].signal_dbm >= w[1].signal_dbm), "the loudest first");
    let first = Network {
        bssid: mac(0x01),
        name: Some("Example Home".into()),
        mhz: 2437,
        width_mhz: 20,
        middle_mhz: 2437,
        signal_dbm: -22,
        security: Security::Wpa2Wpa3,
        stations: Some(2),
        busy_pct: Some(23),
    };
    assert_eq!(all[0], first);
    let is = |n, name: Option<&str>, span, security| {
        let x = get(&all, n);
        assert_eq!(
            (x.name.as_deref(), (x.mhz, x.width_mhz, x.middle_mhz), x.security),
            (name, span, security),
            "{n:x}"
        );
    };
    is(0x03, Some("Example Home"), (5240, 80, 5210), Security::Wpa2Wpa3);
    is(0x17, None, (2462, 20, 2462), Security::Wpa2);
    is(0x60, Some("Fern Street 4"), (2412, 40, 2422), Security::Wpa2);
    is(0x70, Some("Blue Door"), (5260, 160, 5250), Security::Wpa3);
    is(0x80, Some("Office 12"), (5785, 80, 5775), Security::Enterprise);
    is(0x90, None, (2462, 20, 2462), Security::Wep);
    // Nothing in a name may turn the text around or colour a terminal.
    is(0xa0, Some("Caf\u{e9} \\ [31m"), (2432, 20, 2432), Security::Open);
    is(0xb0, Some("Guests"), (2442, 20, 2442), Security::Owe);
    // A device name with a line break pretends to be more.
    is(0xc0, Some("Old Router"), (2457, 20, 2457), Security::Wpa);
}

#[test]
fn widths() {
    let ht = |offset: &str| format!("\tHT operation:\n\t\t * secondary channel offset: {offset}\n");
    let vht = |width: u32, first: u32, second: u32| {
        format!(
            "{}\tVHT operation:\n\t\t * channel width: {width} (x)\n\t\t * center freq segment 1: {first}\n\t\t * \
             center freq segment 2: {second}\n",
            ht("above")
        )
    };
    let span = |lines: String| {
        let n = one(&lines);
        (n.width_mhz, n.middle_mhz)
    };
    assert_eq!(span(String::new()), (20, 5180));
    assert_eq!(span(ht("above")), (40, 5190));
    assert_eq!(span(ht("no secondary")), (20, 5180));
    assert_eq!(span(vht(0, 38, 0)), (40, 5190));
    assert_eq!(span(vht(1, 42, 0)), (80, 5210));
    assert_eq!(span(vht(1, 42, 50)), (160, 5250));
    assert_eq!(span(vht(2, 50, 0)), (160, 5250));
    // Two pieces of 80 MHz: the one with the main channel.
    assert_eq!(span(vht(1, 42, 155)), (80, 5210));
    // It cannot be somewhere else than its main channel.
    for nonsense in [vht(1, 155, 0), vht(1, 0, 0), vht(2, 200, 0), vht(9, 42, 0), vht(1, 4_000_000_000, 1)] {
        assert_eq!(span(nonsense), (40, 5190));
    }
}

#[test]
fn suites() {
    for (suites, security) in [
        ("PSK", Security::Wpa2),
        ("FT/PSK PSK/SHA-256", Security::Wpa2),
        ("PSK SAE", Security::Wpa2Wpa3),
        ("SAE FT/SAE", Security::Wpa3),
        ("IEEE 802.1X", Security::Enterprise),
        ("FT/IEEE 802.1X", Security::Enterprise),
        ("IEEE 802.1X/SUITE-B-192", Security::Enterprise),
        ("OWE", Security::Owe),
        ("00-0f-ac:99", Security::Unknown),
        ("", Security::Unknown),
    ] {
        let n = one(&format!("\tRSN:\t * Version: 1\n\t\t * Authentication suites: {suites}"));
        assert_eq!(n.security, security, "{suites}");
    }
    // The old kind's suites are not the new kind's.
    let both = one("\tWPA:\t * Version: 1\n\t\t * Authentication suites: PSK\n\tRSN:\t * Version: 1\n\t\t * Authentication suites: SAE");
    assert_eq!(both.security, Security::Wpa3);
}

#[test]
fn cut_off_anywhere() {
    for end in (0..SCAN.len()).filter(|i| SCAN.is_char_boundary(*i)) {
        let all = read(&SCAN[..end]);
        assert!(all.len() <= 10);
        for n in &all {
            assert!(channel(n.mhz).is_some() && n.middle_mhz.abs_diff(n.mhz) <= n.width_mhz / 2, "{n:?}");
        }
    }
}

#[test]
fn hostile_text() {
    let head = "BSS 02:00:5e:00:53:60(on wlan0)\n";
    for (lines, count) in [
        ("", 0),
        ("\tfreq: 5180\n", 0),
        ("\tsignal: -60.00 dBm\n", 0),
        ("\tfreq: 5181\n\tsignal: -60 dBm\n", 0),
        ("\tfreq: 99999999999999\n\tsignal: -60 dBm\n", 0),
        ("\tfreq: -5180\n\tsignal: -60 dBm\n", 0),
        ("\tfreq: 5180\n\tsignal: NaN dBm\n", 0),
        ("\tfreq: 5180\n\tsignal: 1e30 dBm\n", 0),
        ("\tfreq: 5180\n\tsignal: 60/100\n", 0),
        ("\tfreq: 5180\n\tsignal: -60.00 dBm\n\tBSS Load:\n\t\t * channel utilisation: 256/255\n", 1),
        ("\tfreq: 5180.0\n\tsignal: -60.00 dBm\n\tSSID: \\xff\\xfe\\x\\xZZ\\\n", 1),
        ("\t\u{e9}\n\tfreq: 5180\n\tsignal: -60 dBm\n\t\t* \n\t\t * :\n\t:\n", 1),
    ] {
        let all = read(&format!("{head}{lines}"));
        assert_eq!(all.len(), count, "{lines}");
        assert!(all.iter().all(|n| n.busy_pct.is_none()));
    }
    for text in ["BSS \n", "BSS 02:00:5e:00:53\n", "BSS é2:00:5e:00:53:6(on wlan0)\n", "BSS Load:\n", "\n\n\t\n", "x"]
    {
        assert_eq!(read(&format!("{text}\tfreq: 5180\n\tsignal: -60 dBm\n")), []);
    }
    // As many as somebody likes to make up.
    let many: String = (0..2000u32)
        .map(|i| {
            format!(
                "BSS 02:00:5e:00:{:02x}:{:02x}(on wlan0)\n\tfreq: 5180\n\tsignal: -{}.00 dBm\n",
                i >> 8,
                i & 255,
                30 + i % 60
            )
        })
        .collect();
    let all = read(&many);
    assert_eq!(all.len(), MAX_NETWORKS);
    assert!(all.iter().all(|n| n.signal_dbm > -40));
}

#[test]
fn heard_twice() {
    let at = |dbm: i32| format!("BSS 02:00:5e:00:53:60(on wlan0)\n\tfreq: 5180\n\tsignal: {dbm}.00 dBm\n");
    for text in [at(-70) + &at(-50), at(-50) + &at(-70)] {
        assert_eq!(read(&text).iter().map(|n| n.signal_dbm).collect::<Vec<_>>(), [-50]);
    }
}

#[test]
fn names() {
    for (raw, clear) in [
        ("Example", Some("Example")),
        ("", None),
        ("\\x00\\x00", None),
        ("   ", None),
        ("\\x20two words\\x20", Some("two words")),
        ("\\xeb\\xb7\\xb0", Some("\u{bdf0}")),
        ("none", Some("none")),
        ("<b>&amp;", Some("<b>&amp;")),
        ("\\xe2\\x80\\x8b", None),
    ] {
        assert_eq!(name(raw).as_deref(), clear, "{raw}");
    }
    assert_eq!(name(&"\\xc3\\xa9".repeat(500)).unwrap().chars().count(), MAX_NAME);
}

#[test]
fn channels() {
    assert_eq!(channel(2412), Some(("2.4", 1)));
    assert_eq!(channel(2484), Some(("2.4", 14)));
    assert_eq!(channel(5785), Some(("5", 157)));
    assert_eq!(channel(5955), Some(("6", 1)));
    for none in [0, 2407, 2413, 2477, 5000, 5181, 5900, 7120, u32::MAX] {
        assert_eq!(channel(none), None);
    }
}

#[test]
fn which_network_this_computer_is_on() {
    let link = "Connected to 06:00:5e:00:53:03 (on wlan0)\n\tSSID: Example Home\n\tfreq: 5240\n\tsignal: -25 dBm\n";
    assert_eq!(read_link(link).as_deref(), Some("Example Home"));
    assert_eq!(read_link("Not connected.\n"), None);
}

#[test]
fn what_iw_complains_about() {
    for (complaint, trouble) in [
        ("command failed: Operation not permitted (-1)\n", Trouble::NotAllowed),
        ("command failed: Device or resource busy (-16)\n", Trouble::Busy),
        ("command failed: No such device (-19)\n", Trouble::NoInterface),
        ("command failed: Network is down (-100)\n", Trouble::TurnedOff),
        ("command failed: Input/output error (-5)\n", Trouble::Failed),
        ("Usage: iw [options] command\n", Trouble::Failed),
        ("", Trouble::Failed),
    ] {
        assert_eq!(judge(complaint), trouble, "{complaint}");
    }
}

/// The name goes into a command that runs with rights over the network.
#[test]
fn names_of_cards() {
    for fine in ["wlan0", "wlp3s0f0u2", "wlx00005e005301", "wl_1.2"] {
        assert!(is_interface(fine), "{fine}");
    }
    for bad in
        ["", "-h", "--debug", "wlan0 scan", "wlan0;id", "../wlan0", "a/b", "wlan0\n", "sixteen-letters-", "wlän0"]
    {
        assert!(!is_interface(bad), "{bad}");
        assert_eq!(look(Ask { interface: bad.into() }), Err(Trouble::NoInterface));
    }
}

#[test]
fn it_goes_there_and_back() {
    let scan = Scan { on: Some("Example Home".into()), networks: read(SCAN) };
    let text = serde_json::to_string(&scan).unwrap();
    assert_eq!(serde_json::from_str::<Scan>(&text).unwrap(), scan);
    assert!(text.contains(r#""security":"WPA2 and WPA3""#), "{text}");
}
