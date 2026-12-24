//! Rounds of checks, one after the other.

use super::*;
use std::path::Path;

const T: Ts = 1_768_440_000;

fn store() -> Store {
    Store::open(Path::new(":memory:")).unwrap()
}

/// Rounds ten seconds apart from `from` on, one for each answer.
fn rounds(b: &mut Book, s: &Store, from: Ts, answers: &[Option<f32>], fault: Fault) -> Option<InternetView> {
    let mut last = None;
    for (i, ms) in answers.iter().enumerate() {
        last = b.round(from + i as i64 * 10, *ms, fault, s);
    }
    last
}

fn told(s: &Store) -> Vec<(Ts, String)> {
    s.events(0, Ts::MAX, None, 100).unwrap().into_iter().rev().map(|e| (e.at - T, e.text)).collect()
}

const OK: Option<f32> = Some(12.0);

#[test]
fn one_lost_answer_is_no_outage() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    let v = rounds(&mut b, &s, T, &[OK, None, OK, None, OK], Fault::Provider).unwrap();
    assert_eq!(v, InternetView { answers: true, ms: OK, since: None, fault: None });
    assert_eq!((s.internet_outages(0).unwrap(), told(&s)), (vec![], vec![]));
}

#[test]
fn an_outage_from_first_silence_to_first_answer() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    let v = rounds(&mut b, &s, T, &[OK, None], Fault::Provider).unwrap();
    assert!(v.answers && v.ms.is_none());
    let v = b.round(T + 20, None, Fault::Provider, &s).unwrap();
    assert_eq!(v, InternetView { answers: false, ms: None, since: Some(T + 10), fault: Some(Fault::Provider) });
    assert_eq!(told(&s), [], "the reason is not certain yet");
    assert!(b.round(T + 30, OK, Fault::Provider, &s).unwrap().answers);
    let o = &s.internet_outages(0).unwrap()[0];
    assert_eq!((o.started_at, o.ended_at, o.fault), (T + 10, Some(T + 30), Fault::Provider));
    let want = [
        (10, "The internet went out beyond the router: the modem or the provider"),
        (30, "The internet is back after 20 s"),
    ];
    assert_eq!(told(&s), want.map(|(t, text)| (t, text.to_string())));
}

#[test]
fn the_router_takes_the_blame_as_soon_as_it_is_known() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    rounds(&mut b, &s, T, &[OK, None, None], Fault::Provider);
    rounds(&mut b, &s, T + 30, &[None; 5], Fault::Router);
    // It is back before the internet is, but it was the reason.
    let v = rounds(&mut b, &s, T + 80, &[None; 3], Fault::Provider).unwrap();
    assert_eq!(v.fault, Some(Fault::Router));
    assert_eq!(s.internet_outages(0).unwrap()[0].fault, Fault::Router);
    assert_eq!(told(&s), [(10, "The internet went out: the router did not answer".to_string())]);
}

#[test]
fn silence_from_the_start_says_nothing() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    assert_eq!(rounds(&mut b, &s, T, &[None; 30], Fault::Provider), None);
    assert!(b.warned && s.internet_minutes(0, Ts::MAX).unwrap().is_empty());
    assert!(b.round(T + 300, OK, Fault::Provider, &s).unwrap().answers);
}

#[test]
fn a_restart_carries_on() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    rounds(&mut b, &s, T, &[OK, OK, None, None, None, None, None, None], Fault::Provider);
    // At once: the same outage goes on.
    let mut b = Book::load(&s, T + 90, 10);
    let v = b.round(T + 90, None, Fault::Provider, &s).unwrap();
    assert_eq!((v.answers, v.since), (false, Some(T + 20)));
    b.round(T + 100, OK, Fault::Provider, &s);
    assert_eq!(s.internet_outages(0).unwrap().len(), 1);

    rounds(&mut b, &s, T + 110, &[None; 10], Fault::Provider);
    // Hours later: nobody knows when it ended, but not only now.
    let mut b = Book::load(&s, T + 9000, 10);
    assert!(b.round(T + 9000, OK, Fault::Provider, &s).unwrap().answers);
    let all = s.internet_outages(0).unwrap();
    assert_eq!((all.len(), all[0].started_at), (2, T + 110));
    assert!(all[0].ended_at.unwrap() < T + 300, "{all:?}");
}

#[test]
fn minutes_are_saved_and_merged() {
    let s = store();
    let mut b = Book::load(&s, T, 10);
    rounds(&mut b, &s, T, &[OK, Some(20.0), None, OK, OK, OK, OK], Fault::Provider);
    let m = s.internet_minutes(0, Ts::MAX).unwrap();
    assert_eq!(m.len(), 1);
    assert_eq!((m[0].ts, m[0].tries, m[0].failed), (T, 6, 1));
    assert_eq!(m[0].ms, Some(MinAvgMax { min: 12.0, avg: 13.6, max: 20.0 }));

    let many = (0..3000).map(|n| InternetMinute { ts: T + n * 60, ..m[0].clone() }).collect();
    let (step, points) = merge(many);
    assert_eq!((step, points.len()), (120, 1500));
    assert_eq!((points[0].tries, points[0].failed), (12, 2));
}

#[test]
fn what_is_to_blame() {
    let mut s = crate::poll::Engine::new(
        &crate::config::Config::demo(),
        Default::default(),
        Arc::new(crate::history::MemoryHistory::default()),
        true,
    )
    .empty(T);
    assert_eq!(fault(&s, T), Fault::Router, "it has never answered");
    (s.router.reachable, s.freshness.last_good_poll) = (true, Some(T));
    assert_eq!(fault(&s, T + 5), Fault::Provider);
    assert_eq!(fault(&s, T + 500), Fault::Router, "the poller is stuck");
    let port = PortView { port: 1, internet: true, link_mbps: Some(2500), to_mbps: None, from_mbps: None };
    s.router.ports = vec![port.clone()];
    assert_eq!(fault(&s, T + 5), Fault::Provider);
    s.router.ports = vec![PortView { link_mbps: None, ..port }];
    assert_eq!(fault(&s, T + 5), Fault::Cable);
}

#[test]
fn the_summary_counts_only_what_lies_in_the_time_asked_for() {
    let o = |from, to| InternetOutage { id: 1, started_at: from, ended_at: to, fault: Fault::Provider };
    let m = InternetMinute { ts: 1000, tries: 6, failed: 0, ms: None };
    let got = summary(&[m.clone(), m], &[o(1900, None), o(500, Some(1100))], 1000, 2000);
    assert_eq!(got, Summary { watched_s: 120, out_s: 200, ms: None });
}
