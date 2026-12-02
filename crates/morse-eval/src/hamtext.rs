//! Generated amateur-radio traffic for training the character prior:
//! ragchew QSOs, contest exchanges, call signs by prefix grammar.
//!
//! The word lists deliberately avoid the names, cities and call signs used
//! in the test corpus (`datasets/corpus/en.txt`), so the prior learns the
//! shape of ham traffic, not the test text.

use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const PREFIXES: &[&str] = &[
    "W", "K", "N", "AA", "AB", "AC", "AD", "AE", "AF", "AG", "AI", "KA", "KB", "KC", "KD", "KE", "KF", "KG", "KI", "KJ", "KK", "KN", "KO", "KQ", "NA", "NB", "NC", "ND", "NE",
    "NF", "NG", "NJ", "NN", "NP", "NQ", "NR", "NS", "NT", "NU", "NV", "NX", "NY", "VE", "VA", "VO", "VY", "G", "M", "GM", "GW", "GI", "MM", "MW", "EI", "F", "DL", "DJ", "DK",
    "DM", "DO", "DG", "DF", "DA", "DR", "ON", "OO", "OR", "PA", "PD", "PE", "PH", "PI", "OK", "OL", "OM", "SP", "SN", "SQ", "SO", "HA", "HG", "YO", "LZ", "S5", "9A", "YU", "YT",
    "E7", "Z3", "SV", "TA", "4X", "CT", "CR", "EA", "EB", "EC", "ED", "EE", "EF", "I", "IK", "IZ", "IW", "IU", "II", "IQ", "HB", "HB9", "OE", "OH", "OG", "SM", "SA", "SE", "SK",
    "LA", "LB", "OZ", "OU", "ES", "YL", "LY", "UA", "RA", "RK", "RN", "RU", "RW", "RX", "RZ", "R", "UT", "UR", "US", "UX", "UY", "EU", "EW", "UN", "JA", "JH", "JR", "JE", "BY",
    "BG", "HL", "DS", "VK", "ZL", "PY", "PP", "PU", "LU", "CE", "CX", "OA", "HK", "YV", "XE", "ZS", "CN", "EA8", "CT3", "TF", "OY", "KP4", "KH6", "KL7", "VU", "9M2", "YB", "DU",
    "HS", "4Z", "A6", "A7",
];
const NAMES: &[&str] = &[
    "ALEX", "ANDY", "ANNA", "BEN", "BILL", "CARL", "CHRIS", "DAN", "DAVE", "DIRK", "ED", "ERIC", "EVA", "FRANK", "FRED", "GARY", "GEORGE", "HANS", "HARRY", "IAN", "IVAN", "JACK",
    "JAN", "JIM", "JOE", "JOSE", "KARL", "KEN", "LARS", "LEO", "LUC", "MARC", "MARIA", "MARK", "MIKE", "NICK", "OLE", "PAUL", "PETE", "PIET", "RAY", "RICK", "ROB", "RON", "SAM",
    "STEVE", "TOM", "TONY", "VIC", "WIM", "YURI",
];
const QTHS: &[&str] = &[
    "PARIS",
    "MADRID",
    "ROME",
    "VIENNA",
    "PRAGUE",
    "OSLO",
    "STOCKHOLM",
    "HELSINKI",
    "DUBLIN",
    "LISBON",
    "WARSAW",
    "BUDAPEST",
    "ATHENS",
    "MUNICH",
    "HAMBURG",
    "AMSTERDAM",
    "ROTTERDAM",
    "UTRECHT",
    "BRUSSELS",
    "ZURICH",
    "GENEVA",
    "MILAN",
    "LYON",
    "SEVILLE",
    "PORTO",
    "KRAKOW",
    "RIGA",
    "TALLINN",
    "KIEV",
    "SOFIA",
    "ZAGREB",
    "TORONTO",
    "OTTAWA",
    "MONTREAL",
    "CHICAGO",
    "DALLAS",
    "DENVER",
    "SEATTLE",
    "MIAMI",
    "OHIO",
    "TEXAS",
    "MAINE",
    "TOKYO",
    "OSAKA",
    "SYDNEY",
    "PERTH",
    "AUCKLAND",
    "CAPE TOWN",
    "NEAR THE COAST",
    "IN THE MOUNTAINS",
    "NR",
];
const RIGS: &[&str] = &["IC7300", "IC7610", "K3", "K4", "KX3", "FT991", "FTDX10", "FT817", "TS590", "TS890", "HOMEBREW", "QRP RIG", "5W", "10W", "50W", "100W", "400W", "KW"];
const ANTS: &[&str] = &["DIPOLE", "VERTICAL", "YAGI", "3 EL YAGI", "LOOP", "EFHW", "INV V", "G5RV", "WIRE", "BEAM", "QUAD", "LONG WIRE", "HEXBEAM"];
const WX: &[&str] = &["SUNNY", "CLOUDY", "RAIN", "SNOW", "WINDY", "FOGGY", "COLD", "WARM", "HOT", "FINE", "CLR", "OVC"];

fn pick<'a>(r: &mut StdRng, xs: &[&'a str]) -> &'a str {
    xs[r.random_range(0..xs.len())]
}

/// A call sign: prefix, digit, 1-3 letter suffix, sometimes /P, /M, /QRP.
pub fn call(r: &mut StdRng) -> String {
    let p = pick(r, PREFIXES);
    let mut s = p.to_string();
    if !p.ends_with(|c: char| c.is_ascii_digit()) {
        s.push(char::from(b'0' + r.random_range(0..10)));
    }
    let n = [1, 2, 2, 3, 3, 3][r.random_range(0..6)];
    for _ in 0..n {
        s.push(char::from(b'A' + r.random_range(0..26)));
    }
    match r.random_range(0..30) {
        0 => s.push_str("/P"),
        1 => s.push_str("/M"),
        2 => s.push_str("/QRP"),
        _ => {}
    }
    s
}

fn rst(r: &mut StdRng) -> String {
    let s = format!("{}{}9", r.random_range(3..=5), r.random_range(3..=9));
    if r.random_bool(0.3) {
        s.replace('9', "N")
    } else {
        s
    }
}

/// Contest number with occasional cut digits (0 = T, 1 = A, 9 = N).
fn cut(n: &str, r: &mut StdRng) -> String {
    if r.random_bool(0.35) {
        n.chars()
            .map(|c| match c {
                '0' => 'T',
                '1' => 'A',
                '9' => 'N',
                c => c,
            })
            .collect()
    } else {
        n.to_string()
    }
}

fn qso(r: &mut StdRng, out: &mut String) {
    let (a, b) = (call(r), call(r));
    let (n, q) = (pick(r, NAMES), pick(r, QTHS));
    let greet = pick(r, &["GM", "GA", "GE", "GD", "HI", "HELLO"]);
    let lines = [
        format!("CQ CQ CQ DE {a} {a} {a} K"),
        format!("{a} DE {b} {b} K"),
        format!("{b} DE {a} {greet} OM TNX FER CALL UR RST {} {} NAME {n} {n} QTH {q} {q} HW? {b} DE {a} KN", rst(r), rst(r)),
        format!(
            "R R {a} DE {b} FB {n} TNX FER RPT UR RST {} NAME {} QTH {} RIG {} ANT {} WX {} TEMP {}C BK",
            rst(r),
            pick(r, NAMES),
            pick(r, QTHS),
            pick(r, RIGS),
            pick(r, ANTS),
            pick(r, WX),
            r.random_range(0..35)
        ),
        format!("R TNX {n} FB QSO PSE QSL VIA BURO 73 ES GL {b} DE {a} SK"),
        format!("TU {} 73 GB DE {b} SK EE", pick(r, NAMES)),
    ];
    for l in lines.iter().take(r.random_range(2..=lines.len())) {
        out.push_str(l);
        out.push('\n');
    }
    let extras = [
        "QRZ?", "QRL?", "QRS PSE", "QRM", "QRN", "QSB", "AGN?", "PSE AGN", "CL", "QRT", "QSY", "QRP", "QTH?", "NAME?", "RST?", "CFM", "SRI", "OK", "FB", "UR", "ES", "HR", "WID",
        "ANT", "PWR", "VY", "73", "88", "CUAGN", "CUL", "BK", "K", "KN", "AR", "SK", "BT", "=",
    ];
    for _ in 0..r.random_range(0..4) {
        out.push_str(pick(r, &extras));
        out.push(' ');
    }
    out.push('\n');
}

fn contest(r: &mut StdRng, out: &mut String) {
    let run = call(r);
    for _ in 0..r.random_range(2..8) {
        let them = call(r);
        let zone = format!("{:02}", r.random_range(1..=40));
        let serial = format!("{:03}", r.random_range(1..=999));
        let exch = if r.random_bool(0.6) { cut(&zone, r) } else { cut(&serial, r) };
        let r5 = if r.random_bool(0.9) { "5NN" } else { "599" };
        match r.random_range(0..4) {
            0 => out.push_str(&format!("CQ TEST {run} {run} TEST\n")),
            1 => out.push_str(&format!("TEST {run}\n")),
            _ => out.push_str(&format!("CQ {run} {run}\n")),
        }
        out.push_str(&format!("{them}\n{them} {r5} {exch}\n"));
        out.push_str(&if r.random_bool(0.5) { format!("TU {r5} {}\n", cut(&format!("{:02}", r.random_range(1..=40)), r)) } else { format!("R {r5} {exch} TU\n") });
        out.push_str(&format!("TU {run} TEST\n"));
        if r.random_bool(0.15) {
            out.push_str(&format!("{} AGN? NR? {them} {r5} {exch}\n", pick(r, &["AGN", "?"])));
        }
    }
}

/// About `chars` characters of generated ham traffic.
pub fn ham_corpus(chars: usize, seed: u64) -> String {
    let mut r = StdRng::seed_from_u64(seed);
    let mut out = String::with_capacity(chars + 512);
    while out.len() < chars {
        if r.random_bool(0.5) {
            qso(&mut r, &mut out);
        } else {
            contest(&mut r, &mut out);
        }
    }
    out
}
