// Rust port of the ./todo bash script (todo-bash). Same commands, same output, same store.
// std only, so building needs nothing but rustc: `devenv shell build-todo`.
use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const TASK_FIELDS: &[&str] = &[
    "id", "title", "status", "priority", "tags", "deadline", "scheduled", "effort", "repeat", "parent", "after",
    "alarm", "created", "closed",
];
const EVENT_FIELDS: &[&str] = &["id", "title", "start", "end", "kind", "attend", "reason", "uid"];
const USAGE: &str = r#"todo add "title" [key=value ...]   create task, prints id
todo set ID key=value ...          change fields
todo note ID "text"                append a line to the task description
todo log ID "text"                 append to the task log
todo done ID [text] | wait ID text | cancel ID [text] | start ID
                                   done on a task with repeat= moves scheduled forward instead
todo notes ID                      numbered description lines
todo editnote ID N "text"          replace description line N
todo unnote ID N                   delete description line N
todo show ID                       print task
todo check                         dependency problems: blocker undated or due on/after the task it blocks
todo find "text" [--all]           search titles and descriptions (case-insensitive)
todo tree ID [--all]               task with all its subtasks
todo list [key=value ...] [--all]  open tasks (todo/next/wait); filters: status tag priority parent
todo next [N]                      open non-wait tasks ranked by deadline, then priority
todo alarms                        open tasks whose alarm time has passed (also printed atop next, list, agenda)
todo ack ID                        silence the alarm of a task (clears alarm=)
keys: title status(todo|next|wait|done|cancelled) priority(A|B|C) tags(a,b)
      deadline("YYYY-MM-DD HH:MM") scheduled alarm("YYYY-MM-DD HH:MM") effort(H:MM) parent(ID)
      after(ID,ID: tasks that must be finished first)
      repeat("2 days", "1 week", "6 months": added to the done date)

todo agenda [DAYS] [from=YYYY-MM-DD]  events + task deadlines/scheduled per day (default 7 days from today)
todo ev add "title" start="YYYY-MM-DD HH:MM" [end=...] [kind=...] [attend=...] [reason=...]
todo ev set ID key=value ...       change an event
todo ev skip ID "reason"           not attending (attend=no)
todo ev go ID                      attending (attend=yes, clears reason)
todo ev rm ID                      delete an event
todo ev show ID | ev list [from=DATE] [to=DATE] [kind=...]
todo ev import FILE.ics [kind=class]  add or update events by UID; keeps attend and reason
event kinds: class friends family personal other
"#;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

fn tdir() -> PathBuf {
    ROOT.get().unwrap().join("tasks")
}
fn edir() -> PathBuf {
    ROOT.get().unwrap().join("events")
}
fn die(msg: &str) -> ! {
    eprintln!("{}", msg);
    exit(1)
}
fn out(s: &str) {
    let _ = std::io::stdout().write_all(s.as_bytes());
}

// ---------- time (everything is "naive local" seconds; the offset comes from `date +%z`, one spawn per run) ----------
fn tz_offset() -> i64 {
    static OFF: OnceLock<i64> = OnceLock::new();
    *OFF.get_or_init(|| {
        let s = Command::new("date")
            .arg("+%z")
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default();
        if s.len() == 5 && s.is_ascii() {
            let sign = if s.starts_with('-') { -1 } else { 1 };
            let h: i64 = s[1..3].parse().unwrap_or(0);
            let m: i64 = s[3..5].parse().unwrap_or(0);
            sign * (h * 3600 + m * 60)
        } else {
            0
        }
    })
}
fn now_naive() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + tz_offset()
}
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = (if z >= 0 { z } else { z - 146096 }) / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
fn dim(y: i64, m: i64) -> i64 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ => {
            if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                29
            } else {
                28
            }
        }
    }
}
fn num(s: &str) -> Option<i64> {
    if !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}
fn parse_date(s: &str) -> Option<i64> {
    if s.len() != 10 || !s.is_ascii() || &s[4..5] != "-" || &s[7..8] != "-" {
        return None;
    }
    let (y, m, d) = (num(&s[0..4])?, num(&s[5..7])?, num(&s[8..10])?);
    if !(1..=12).contains(&m) || d < 1 || d > dim(y, m) {
        return None;
    }
    Some(days_from_civil(y, m, d))
}
fn parse_hm(s: &str) -> Option<i64> {
    if s.len() != 5 || !s.is_ascii() || &s[2..3] != ":" {
        return None;
    }
    let (h, m) = (num(&s[0..2])?, num(&s[3..5])?);
    if h > 23 || m > 59 {
        None
    } else {
        Some(h * 3600 + m * 60)
    }
}
// "YYYY-MM-DD" or "YYYY-MM-DD HH:MM"
fn parse_dt(s: &str) -> Option<i64> {
    if s.len() == 10 {
        return parse_date(s).map(|d| d * 86400);
    }
    if s.len() == 16 && s.is_ascii() && &s[10..11] == " " {
        return Some(parse_date(&s[0..10])? * 86400 + parse_hm(&s[11..16])?);
    }
    None
}
fn is_dt_full(s: &str) -> bool {
    s.len() == 16 && parse_dt(s).is_some()
}
fn fmt_date(days: i64) -> String {
    let (y, m, d) = civil_from_days(days);
    format!("{:04}-{:02}-{:02}", y, m, d)
}
fn fmt_dt(secs: i64) -> String {
    let r = secs.rem_euclid(86400);
    format!("{} {:02}:{:02}", fmt_date(secs.div_euclid(86400)), r / 3600, (r % 3600) / 60)
}
fn today_days() -> i64 {
    now_naive().div_euclid(86400)
}
fn skip_chars(s: &str, n: usize) -> String {
    s.chars().skip(n).collect()
}
fn take_chars(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}
// deadline seconds; a date-only deadline means 23:59 that day
fn dlsec(d: &str) -> Option<i64> {
    if d.is_empty() {
        return None;
    }
    if d.contains(':') {
        parse_dt(d)
    } else {
        parse_dt(&format!("{} 23:59", d))
    }
}

// ---------- a task or event file: lines, with a "---" frontmatter on top ----------
struct Doc {
    l: Vec<String>,
}
impl Doc {
    fn parse(text: &str) -> Doc {
        let mut l: Vec<String> = text.split('\n').map(String::from).collect();
        if l.last().map_or(false, |x| x.is_empty()) {
            l.pop();
        }
        Doc { l }
    }
    fn has_fm(&self) -> bool {
        self.l.first().map(|s| s.as_str()) == Some("---")
    }
    fn fm_close(&self) -> Option<usize> {
        if !self.has_fm() {
            return None;
        }
        (1..self.l.len()).find(|&i| self.l[i] == "---")
    }
    fn get(&self, k: &str) -> String {
        if !self.has_fm() {
            return String::new();
        }
        let end = self.fm_close().unwrap_or(self.l.len());
        for line in &self.l[1..end] {
            if let Some(i) = line.find(':') {
                if &line[..i] == k {
                    let v = &line[i + 1..];
                    return v.strip_prefix(' ').unwrap_or(v).to_string();
                }
            }
        }
        String::new()
    }
    fn put(&mut self, k: &str, v: &str) {
        if !self.has_fm() {
            return;
        }
        let close = self.fm_close();
        let end = close.unwrap_or(self.l.len());
        let mut done = false;
        for i in 1..end {
            if let Some(c) = self.l[i].find(':') {
                if &self.l[i][..c] == k {
                    self.l[i] = format!("{}: {}", k, v);
                    done = true;
                }
            }
        }
        if !done {
            if let Some(e) = close {
                self.l.insert(e, format!("{}: {}", k, v));
            }
        }
    }
    // description lines: non-blank lines between the frontmatter and "## Log", as (line index, text)
    fn notes(&self) -> Vec<(usize, String)> {
        let mut v = vec![];
        let close = match self.fm_close() {
            Some(c) => c,
            None => return v,
        };
        for i in close + 1..self.l.len() {
            if self.l[i] == "## Log" {
                break;
            }
            if !self.l[i].trim().is_empty() {
                v.push((i, self.l[i].clone()));
            }
        }
        v
    }
    fn squeeze(&mut self) {
        let mut o: Vec<String> = Vec::with_capacity(self.l.len());
        for s in self.l.drain(..) {
            if s.is_empty() && o.last().map_or(false, |x| x.is_empty()) {
                continue;
            }
            o.push(s);
        }
        self.l = o;
    }
    fn log(&mut self, text: &str) {
        clean(text);
        self.l.push(format!("- [{}] {}", fmt_dt(now_naive()), text));
    }
    fn text(&self) -> String {
        let mut s = self.l.join("\n");
        s.push('\n');
        s
    }
}

fn clean(v: &str) {
    if v.contains('\n') || v.contains('\r') {
        die("newlines are not allowed");
    }
}
fn read_doc(p: &Path) -> Doc {
    match fs::read(p) {
        Ok(b) => Doc::parse(&String::from_utf8_lossy(&b)),
        Err(_) => die(&format!("cannot read {}", p.display())),
    }
}
fn save(p: &Path, d: &Doc) {
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    if fs::write(&tmp, d.text()).is_err() || fs::rename(&tmp, p).is_err() {
        die(&format!("cannot write {}", p.display()));
    }
}
fn list_ids(dir: &Path) -> Vec<u32> {
    let mut v: Vec<u32> = vec![];
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if n.len() == 7 && n.ends_with(".md") && n[..4].bytes().all(|b| b.is_ascii_digit()) {
                v.push(n[..4].parse().unwrap());
            }
        }
    }
    v.sort();
    v
}
fn isid(s: &str) -> Option<u32> {
    if s.len() >= 1 && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()) {
        let n: u32 = s.parse().ok()?;
        if n > 0 {
            return Some(n);
        }
    }
    None
}
fn tfile(id: u32) -> PathBuf {
    tdir().join(format!("{:04}.md", id))
}
fn efile(id: u32) -> PathBuf {
    edir().join(format!("{:04}.md", id))
}
fn need(s: &str) -> u32 {
    let id = isid(s).unwrap_or_else(|| die(&format!("bad id {}", s)));
    if !tfile(id).is_file() {
        die(&format!("no task {}", s));
    }
    id
}
fn eneed(s: &str) -> u32 {
    let id = isid(s).unwrap_or_else(|| die(&format!("bad id {}", s)));
    if !efile(id).is_file() {
        die(&format!("no event {}", s));
    }
    id
}
fn split_kv(kv: &str) -> (&str, &str) {
    match kv.split_once('=') {
        Some(x) => x,
        None => die(&format!("expected key=value, got {}", kv)),
    }
}

// ---------- task field checks ----------
fn valid_tags(v: &str) -> bool {
    let ok = |s: &str| s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    let mut parts = v.split(',');
    if !ok(parts.next().unwrap_or("")) {
        return false;
    }
    parts.all(|p| !p.is_empty() && ok(p))
}
fn valid_effort(v: &str) -> bool {
    match v.split_once(':') {
        Some((h, m)) => {
            h.len() >= 1
                && h.len() <= 3
                && h.bytes().all(|b| b.is_ascii_digit())
                && m.len() == 2
                && m.as_bytes()[0] >= b'0'
                && m.as_bytes()[0] <= b'5'
                && m.as_bytes()[1].is_ascii_digit()
        }
        None => false,
    }
}
fn valid_repeat(v: &str) -> bool {
    match v.split_once(' ') {
        Some((n, u)) => {
            n.len() >= 1
                && n.len() <= 3
                && n.bytes().all(|b| b.is_ascii_digit())
                && ["day", "days", "week", "weeks", "month", "months"].contains(&u)
        }
        None => false,
    }
}
fn valid_after(v: &str) -> bool {
    v.split(',').all(|p| p.len() >= 1 && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_digit()))
}
fn after_of(id: u32) -> Vec<u32> {
    if !tfile(id).is_file() {
        return vec![];
    }
    read_doc(&tfile(id)).get("after").split(',').filter_map(|s| s.parse::<u32>().ok()).collect()
}
// true if `from` depends (through after=) on `target`
fn reaches(from: u32, target: u32) -> bool {
    let mut seen: HashSet<u32> = HashSet::new();
    let mut stack = vec![from];
    let mut n = 0;
    while let Some(cur) = stack.pop() {
        if cur == target {
            return true;
        }
        if !seen.insert(cur) {
            continue;
        }
        n += 1;
        if n >= 1000 {
            return true;
        }
        stack.extend(after_of(cur));
    }
    false
}
fn check_field(id: u32, k: &str, v: &str) {
    clean(v);
    if !TASK_FIELDS.contains(&k) {
        die(&format!("unknown key {}", k));
    }
    match k {
        "id" | "created" | "closed" => die(&format!("{} is read-only", k)),
        "title" => {
            if v.is_empty() {
                die("empty title")
            }
        }
        "status" => {
            if !["todo", "next", "wait", "done", "cancelled"].contains(&v) {
                die(&format!("bad status {}", v))
            }
        }
        "priority" => {
            if !["A", "B", "C", ""].contains(&v) {
                die(&format!("bad priority {}", v))
            }
        }
        "effort" => {
            if !(v.is_empty() || valid_effort(v)) {
                die(&format!("bad effort {}", v))
            }
        }
        "deadline" | "scheduled" | "alarm" => {
            if !(v.is_empty() || parse_dt(v).is_some()) {
                die(&format!("bad date {}", v))
            }
        }
        "repeat" => {
            if !(v.is_empty() || valid_repeat(v)) {
                die(&format!("bad repeat {}", v))
            }
        }
        "tags" => {
            if !valid_tags(v) {
                die(&format!("bad tags {}", v))
            }
        }
        "parent" => {
            if v.is_empty() {
                return;
            }
            let p0 = need(v);
            if p0 == id {
                die("task cannot be its own parent");
            }
            let mut p = p0.to_string();
            let mut n = 0;
            while !p.is_empty() {
                let pid = need(&p);
                if pid == id {
                    die("parent cycle");
                }
                p = read_doc(&tfile(pid)).get("parent");
                n += 1;
                if n >= 100 {
                    die("parent chain too deep");
                }
            }
        }
        "after" => {
            if v.is_empty() {
                return;
            }
            if !valid_after(v) {
                die(&format!("bad after {} (use ids like 12,40)", v));
            }
            for b in v.split(',') {
                let bid = need(b);
                if bid == id {
                    die("task cannot come after itself");
                }
                if reaches(bid, id) {
                    die(&format!("after cycle: {} already comes after {}", b, id));
                }
            }
        }
        _ => {}
    }
}
fn status_mut(d: &mut Doc, st: &str, txt: &str) {
    clean(txt);
    d.put("status", st);
    d.put("closed", &if st == "done" || st == "cancelled" { fmt_dt(now_naive()) } else { String::new() });
    d.log(&format!("status -> {}{}", st, if txt.is_empty() { String::new() } else { format!(": {}", txt) }));
}
fn setkv(d: &mut Doc, id: u32, kvs: &[String]) {
    for kv in kvs {
        let (k, v) = split_kv(kv);
        check_field(id, k, v);
    }
    for kv in kvs {
        let (k, v) = split_kv(kv);
        if k == "status" {
            status_mut(d, v, "");
        } else {
            d.put(k, v);
        }
    }
}
fn is_open(st: &str) -> bool {
    st == "todo" || st == "next" || st == "wait"
}
// open tasks whose alarm time has passed, one "ALARM" line each
fn alarm_lines() -> String {
    let (ids, m) = load_all();
    let now = now_naive();
    let mut o = String::new();
    for id in ids {
        if let Some(d) = m.get(&id) {
            let al = d.get("alarm");
            if is_open(&d.get("status")) && parse_dt(&al).map_or(false, |t| t <= now) {
                o.push_str(&format!("ALARM {} #{} {}\n", al, id, d.get("title")));
            }
        }
    }
    o
}
fn row(id: u32, d: &Doc) -> String {
    let dash = |s: String| if s.is_empty() { "-".to_string() } else { s };
    let tg = d.get("tags");
    format!(
        "{:>4}  {:<9} {:<1}  {:<16} {:<6} {}{}",
        id,
        d.get("status"),
        dash(d.get("priority")),
        dash(d.get("deadline")),
        dash(d.get("effort")),
        d.get("title"),
        if tg.is_empty() { String::new() } else { format!("  [{}]", tg) }
    )
}
fn load_all() -> (Vec<u32>, HashMap<u32, Doc>) {
    let ids = list_ids(&tdir());
    // one reader thread per core of the machine this runs on (rc laptop, travel laptop, ...), decided at runtime
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
    let threads = cores.min(ids.len().max(1));
    let chunk = (ids.len() + threads - 1) / threads.max(1);
    let mut m = HashMap::new();
    if chunk > 0 {
        std::thread::scope(|s| {
            let hs: Vec<_> = ids
                .chunks(chunk)
                .map(|part| {
                    s.spawn(move || {
                        part.iter()
                            .filter_map(|&id| {
                                fs::read(tfile(id)).ok().map(|b| (id, Doc::parse(&String::from_utf8_lossy(&b))))
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            for h in hs {
                m.extend(h.join().unwrap_or_default());
            }
        });
    }
    (ids, m)
}
fn blockers(d: &Doc, all: &HashMap<u32, Doc>) -> Vec<u32> {
    d.get("after")
        .split(',')
        .filter_map(|s| s.parse::<u32>().ok())
        .filter(|b| all.get(b).map_or(false, |bd| is_open(&bd.get("status"))))
        .collect()
}

// ---------- events ----------
fn echeck(k: &str, v: &str) {
    clean(v);
    if !EVENT_FIELDS.contains(&k) {
        die(&format!("unknown key {}", k));
    }
    match k {
        "id" | "uid" => die(&format!("{} is read-only", k)),
        "title" => {
            if v.is_empty() {
                die("empty title")
            }
        }
        "start" => {
            if !is_dt_full(v) {
                die(&format!("bad start {} (use YYYY-MM-DD HH:MM)", v))
            }
        }
        "end" => {
            if !(v.is_empty() || is_dt_full(v)) {
                die(&format!("bad end {} (use YYYY-MM-DD HH:MM)", v))
            }
        }
        "kind" => {
            if !["class", "friends", "family", "personal", "other"].contains(&v) {
                die(&format!("bad kind {}", v))
            }
        }
        "attend" => {
            if !["yes", "no", "maybe", ""].contains(&v) {
                die(&format!("bad attend {}", v))
            }
        }
        _ => {}
    }
}
fn eapply(d: &mut Doc, kvs: &[String]) {
    for kv in kvs {
        let (k, v) = split_kv(kv);
        echeck(k, v);
    }
    let backup = d.l.clone();
    for kv in kvs {
        let (k, v) = split_kv(kv);
        d.put(k, v);
    }
    let (s, e) = (d.get("start"), d.get("end"));
    if !e.is_empty() && e < s {
        d.l = backup;
        die("end before start");
    }
}
fn ewrite(id: u32, title: &str, s: &str, e: &str, kind: &str, uid: &str, desc: &str) -> Doc {
    let mut t = format!(
        "---\nid: {}\ntitle: {}\nstart: {}\nend: {}\nkind: {}\nattend: \nreason: \nuid: {}\n---\n",
        id, title, s, e, kind, uid
    );
    if !desc.is_empty() {
        t.push_str(&format!("\n{}\n", desc));
    }
    Doc::parse(&t)
}
fn enext() -> u32 {
    list_ids(&edir()).last().copied().unwrap_or(0) + 1
}
fn un(v: &str) -> String {
    let mut s = v.replace("\\n", " / ").replace("\\N", " / ").replace("\\,", ",").replace("\\;", ";").replace("\\\\", "\\");
    s = s.chars().map(|c| if c == '\t' || (c as u32) < 32 { ' ' } else { c }).collect();
    loop {
        if let Some(r) = s.strip_prefix(" / ") {
            s = r.to_string();
        } else if let Some(r) = s.strip_prefix(' ') {
            s = r.to_string();
        } else {
            break;
        }
    }
    loop {
        if let Some(r) = s.strip_suffix(" / ") {
            s = r.to_string();
        } else if let Some(r) = s.strip_suffix(' ') {
            s = r.to_string();
        } else {
            break;
        }
    }
    s
}
fn ics_dt(v: &str) -> String {
    let alld = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    if v.len() == 8 && alld(v) {
        return format!("{}-{}-{} 00:00", &v[0..4], &v[4..6], &v[6..8]);
    }
    let z = v.ends_with('Z');
    let core = if z { &v[..v.len() - 1] } else { v };
    if core.len() == 15 && core.is_ascii() && &core[8..9] == "T" && alld(&core[0..8]) && alld(&core[9..15]) {
        let r = format!("{}-{}-{} {}:{}", &core[0..4], &core[4..6], &core[6..8], &core[9..11], &core[11..13]);
        if z {
            return match parse_dt(&r) {
                Some(n) => fmt_dt(n + tz_offset()),
                None => "bad".into(),
            };
        }
        return r;
    }
    "bad".into()
}
fn valid_uid(u: &str) -> bool {
    !u.is_empty()
        && u.len() <= 200
        && u.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._:+-".contains(&b))
}

fn ev(a: &[String]) {
    fs::create_dir_all(edir()).ok();
    let sub = a.first().map(|s| s.as_str()).unwrap_or("");
    let rest = if a.is_empty() { &a[0..0] } else { &a[1..] };
    let arg = |i: usize| rest.get(i).map(|s| s.as_str()).unwrap_or("");
    match sub {
        "add" => {
            if rest.is_empty() {
                die("usage: todo ev add \"title\" start=... [end=...] [kind=...]");
            }
            let title = &rest[0];
            echeck("title", title);
            let kvs = &rest[1..];
            let (mut s, mut e, mut k) = ("", "", "other");
            for kv in kvs {
                let (key, v) = split_kv(kv);
                echeck(key, v);
                match key {
                    "start" => s = v,
                    "end" => e = v,
                    "kind" => k = v,
                    _ => {}
                }
            }
            if s.is_empty() {
                die("start is required");
            }
            let id = enext();
            if id > 9999 {
                die("event store full");
            }
            let mut d = ewrite(id, title, s, e, k, "", "");
            eapply(&mut d, kvs);
            save(&efile(id), &d);
            out(&format!("{}\n", id));
        }
        "set" => {
            let id = eneed(arg(0));
            if rest.len() < 2 {
                die("nothing to set");
            }
            let mut d = read_doc(&efile(id));
            eapply(&mut d, &rest[1..]);
            save(&efile(id), &d);
        }
        "skip" => {
            let id = eneed(arg(0));
            if arg(1).is_empty() {
                die("skip needs a reason");
            }
            let mut d = read_doc(&efile(id));
            eapply(&mut d, &["attend=no".to_string(), format!("reason={}", arg(1))]);
            save(&efile(id), &d);
        }
        "go" => {
            let id = eneed(arg(0));
            let mut d = read_doc(&efile(id));
            eapply(&mut d, &["attend=yes".to_string(), "reason=".to_string()]);
            save(&efile(id), &d);
        }
        "rm" => {
            let id = eneed(arg(0));
            let _ = fs::remove_file(efile(id));
        }
        "show" => {
            let id = eneed(arg(0));
            out(&String::from_utf8_lossy(&fs::read(efile(id)).unwrap_or_default()));
        }
        "list" => {
            let (mut from, mut to, mut kind) = (String::new(), String::new(), String::new());
            for x in rest {
                if let Some(v) = x.strip_prefix("from=") {
                    from = v.into();
                } else if let Some(v) = x.strip_prefix("to=") {
                    to = v.into();
                } else if let Some(v) = x.strip_prefix("kind=") {
                    kind = v.into();
                } else {
                    die(&format!("bad filter {}", x));
                }
            }
            let shape = |s: &str| {
                s.len() == 10
                    && s.bytes().enumerate().all(|(i, b)| if i == 4 || i == 7 { b == b'-' } else { b.is_ascii_digit() })
            };
            if !from.is_empty() && !shape(&from) {
                die(&format!("bad from {}", from));
            }
            if !to.is_empty() && !shape(&to) {
                die(&format!("bad to {}", to));
            }
            let mut lines: Vec<String> = vec![];
            for id in list_ids(&edir()) {
                let d = read_doc(&efile(id));
                let (s, e, k, at, r) = (d.get("start"), d.get("end"), d.get("kind"), d.get("attend"), d.get("reason"));
                let day = take_chars(&s, 10);
                if !((from.is_empty() || day >= from) && (to.is_empty() || day <= to) && (kind.is_empty() || k == kind)) {
                    continue;
                }
                let idn: i64 = d.get("id").trim().parse().unwrap_or(0);
                lines.push(format!(
                    "{}\t{:>4}  {}-{}  {:<8} {:<5} {}{}",
                    s,
                    idn,
                    s,
                    skip_chars(&e, 11),
                    k,
                    if at.is_empty() { "-".to_string() } else { at },
                    d.get("title"),
                    if r.is_empty() { String::new() } else { format!("  ({})", r) }
                ));
            }
            lines.sort();
            for l in lines {
                out(&format!("{}\n", l.split_once('\t').map(|x| x.1).unwrap_or("")));
            }
        }
        "import" => {
            let src = arg(0);
            let text = match fs::read(src) {
                Ok(b) => String::from_utf8_lossy(&b).into_owned(),
                Err(_) => die(&format!("no file {}", src)),
            };
            let mut kind = "class".to_string();
            if !arg(1).is_empty() {
                match arg(1).strip_prefix("kind=") {
                    Some(k) => {
                        echeck("kind", k);
                        kind = k.to_string();
                    }
                    None => die(&format!("bad option {}", arg(1))),
                }
            }
            let mut idx: HashMap<String, PathBuf> = HashMap::new();
            for id in list_ids(&edir()) {
                let u = read_doc(&efile(id)).get("uid");
                idx.entry(u).or_insert_with(|| efile(id));
            }
            let mut lines: Vec<String> = vec![];
            for raw in text.split('\n') {
                let raw = raw.strip_suffix('\r').unwrap_or(raw);
                if raw.starts_with(' ') || raw.starts_with('\t') {
                    if let Some(last) = lines.last_mut() {
                        last.push_str(&raw[1..]);
                    }
                    continue;
                }
                lines.push(raw.to_string());
            }
            let (mut added, mut updated, mut skipped) = (0, 0, 0);
            let mut inv = false;
            let (mut u, mut s, mut e, mut t, mut desc) = (String::new(), String::new(), String::new(), String::new(), String::new());
            let mut next_id = enext();
            for l in &lines {
                if l == "BEGIN:VEVENT" {
                    inv = true;
                    u.clear();
                    s.clear();
                    e.clear();
                    t.clear();
                    desc.clear();
                    continue;
                }
                if l == "END:VEVENT" {
                    if inv {
                        let uid: String = u.chars().filter(|c| (*c as u32) >= 32).collect();
                        let bad = uid.is_empty()
                            || t.is_empty()
                            || !is_dt_full(&s)
                            || (!e.is_empty() && !is_dt_full(&e))
                            || (!e.is_empty() && e < s)
                            || !valid_uid(&uid);
                        if bad {
                            skipped += 1;
                        } else if let Some(p) = idx.get(&uid).cloned() {
                            let mut d = read_doc(&p);
                            d.put("title", &t);
                            d.put("start", &s);
                            d.put("end", &e);
                            save(&p, &d);
                            updated += 1;
                        } else {
                            if next_id > 9999 {
                                die("event store full");
                            }
                            let p = efile(next_id);
                            save(&p, &ewrite(next_id, &t, &s, &e, &kind, &uid, &desc));
                            idx.insert(uid, p);
                            next_id += 1;
                            added += 1;
                        }
                    }
                    inv = false;
                    continue;
                }
                if !inv {
                    continue;
                }
                let mut q = false;
                let mut c = None;
                for (i, ch) in l.char_indices() {
                    if ch == '"' {
                        q = !q;
                    } else if ch == ':' && !q {
                        c = Some(i);
                        break;
                    }
                }
                let c = match c {
                    Some(c) => c,
                    None => continue,
                };
                let key = l[..c].split(';').next().unwrap_or("");
                let val = &l[c + 1..];
                match key {
                    "UID" => u = val.to_string(),
                    "SUMMARY" => t = un(val),
                    "DESCRIPTION" => desc = un(val),
                    "DTSTART" => s = ics_dt(val),
                    "DTEND" => e = ics_dt(val),
                    _ => {}
                }
            }
            out(&format!("added {}, updated {}, skipped {}\n", added, updated, skipped));
        }
        _ => die(&format!("unknown ev command {}", sub)),
    }
}

fn agenda(a: &[String]) {
    let mut days: i64 = 7;
    let mut from = fmt_date(today_days());
    for x in a {
        if let Some(f) = x.strip_prefix("from=") {
            from = f.to_string();
        } else if x.len() >= 1 && x.len() <= 3 && x.bytes().all(|b| b.is_ascii_digit()) {
            days = x.parse().unwrap();
        } else {
            die(&format!("bad agenda argument {}", x));
        }
    }
    let fd = parse_date(&from).unwrap_or_else(|| die(&format!("bad from {}", from)));
    if days < 1 {
        die("days must be at least 1");
    }
    let to = fmt_date(fd + days - 1);
    let today = fmt_date(today_days());
    let inr = |d: &str| d >= from.as_str() && d <= to.as_str();
    let mut items: Vec<(String, String, i64, String)> = vec![];
    for id in list_ids(&edir()) {
        let d = read_doc(&efile(id));
        let (s, e, k, at, r, t) = (d.get("start"), d.get("end"), d.get("kind"), d.get("attend"), d.get("reason"), d.get("title"));
        let day = take_chars(&s, 10);
        if !inr(&day) {
            continue;
        }
        let mark = if at == "no" { "x" } else if at == "maybe" { "?" } else { "o" };
        let tail = if at == "no" {
            format!("  skip: {}", r)
        } else if r.is_empty() {
            String::new()
        } else {
            format!("  {}", r)
        };
        let tm = skip_chars(&s, 11);
        items.push((day, tm.clone(), 1, format!("{}-{}  {} {}  [{}]{}", tm, skip_chars(&e, 11), mark, t, k, tail)));
    }
    for id in list_ids(&tdir()) {
        let d = read_doc(&tfile(id));
        let st = d.get("status");
        if !is_open(&st) {
            continue;
        }
        let (dl, sc, t) = (d.get("deadline"), d.get("scheduled"), d.get("title"));
        let idn: i64 = d.get("id").trim().parse().unwrap_or(0);
        if !dl.is_empty() {
            let day = take_chars(&dl, 10);
            let tm = if dl.chars().count() > 10 { skip_chars(&dl, 11) } else { String::new() };
            if day < today && from <= today {
                items.push(("0000-00-00".into(), String::new(), 0, format!("       ! {}  (task {}, due {})", t, idn, dl)));
            } else if inr(&day) {
                items.push((
                    day,
                    if tm.is_empty() { "99:99".into() } else { tm.clone() },
                    2,
                    format!("{:<11}  ! {}  (task {}{})", tm, t, idn, if st == "wait" { ", wait" } else { "" }),
                ));
            }
        }
        if !sc.is_empty() {
            let day = take_chars(&sc, 10);
            if inr(&day) {
                items.push((day, "00:00".into(), 3, format!("{:<11}  > {}  (task {})", "", t, idn)));
            }
        }
    }
    items.sort_by(|x, y| {
        x.0.cmp(&y.0)
            .then(x.1.cmp(&y.1))
            .then(x.2.cmp(&y.2))
            .then_with(|| format!("{}\t{}\t{}\t{}", x.0, x.1, x.2, x.3).cmp(&format!("{}\t{}\t{}\t{}", y.0, y.1, y.2, y.3)))
    });
    if items.is_empty() {
        out("nothing scheduled\n");
        return;
    }
    let mut o = String::new();
    let mut last = String::new();
    for (d, _, _, txt) in &items {
        if *d != last {
            if !last.is_empty() {
                o.push('\n');
            }
            if d == "0000-00-00" {
                o.push_str("Overdue\n");
            } else {
                match parse_date(d) {
                    Some(n) => {
                        let (_, m, dd) = civil_from_days(n);
                        let wd = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"][(n + 4).rem_euclid(7) as usize];
                        let mo = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"][(m - 1) as usize];
                        o.push_str(&format!("{} {:02} {}\n", wd, dd, mo));
                    }
                    None => o.push_str(&format!("{}\n", d)),
                }
            }
            last = d.clone();
        }
        o.push_str(&format!("  {}\n", txt));
    }
    out(&o);
}

fn add_months(days: i64, n: i64) -> i64 {
    let (y, m, d) = civil_from_days(days);
    let t = y * 12 + (m - 1) + n;
    days_from_civil(t.div_euclid(12), t.rem_euclid(12) + 1, 1) + d - 1
}

fn main() {
    let a: Vec<String> = env::args_os().skip(1).map(|x| x.to_string_lossy().into_owned()).collect();
    let root = env::var("TODO_ROOT").map(PathBuf::from).unwrap_or_else(|_| {
        env::current_exe().ok().and_then(|p| p.parent().map(|x| x.to_path_buf())).unwrap_or_default()
    });
    ROOT.set(root).ok();
    fs::create_dir_all(tdir()).ok();
    let cmd = a.first().map(|s| s.as_str()).unwrap_or("");
    let rest: &[String] = if a.is_empty() { &a[0..0] } else { &a[1..] };
    let arg = |i: usize| rest.get(i).map(|s| s.as_str()).unwrap_or("");
    if ["next", "list", "agenda"].contains(&cmd) {
        out(&alarm_lines());
    }
    match cmd {
        "ev" => ev(rest),
        "agenda" => agenda(rest),
        "alarms" => out(&alarm_lines()),
        "ack" => {
            let id = need(arg(0));
            let mut d = read_doc(&tfile(id));
            d.put("alarm", "");
            d.log("alarm acked");
            save(&tfile(id), &d);
        }
        "add" => {
            if rest.is_empty() {
                die("usage: todo add \"title\" [key=value ...]");
            }
            check_field(0, "title", &rest[0]);
            for kv in &rest[1..] {
                let (k, v) = split_kv(kv);
                if k != "parent" {
                    check_field(0, k, v);
                }
            }
            let id = list_ids(&tdir()).last().copied().unwrap_or(0) + 1;
            if id > 9999 {
                die("task store full");
            }
            let mut d = Doc::parse(&format!(
                "---\nid: {}\ntitle: {}\nstatus: todo\npriority: B\ntags: \ndeadline: \nscheduled: \neffort: \nrepeat: \nparent: \nafter: \ncreated: {}\nclosed: \n---\n\n## Log\n",
                id,
                rest[0],
                fmt_dt(now_naive())
            ));
            setkv(&mut d, id, &rest[1..]);
            save(&tfile(id), &d);
            out(&format!("{}\n", id));
        }
        "set" => {
            let id = need(arg(0));
            if rest.len() < 2 {
                die("nothing to set");
            }
            let mut d = read_doc(&tfile(id));
            setkv(&mut d, id, &rest[1..]);
            d.log(&format!("set {}", rest[1..].join(" ")));
            save(&tfile(id), &d);
        }
        "log" => {
            let id = need(arg(0));
            if arg(1).is_empty() {
                die("empty log text");
            }
            let mut d = read_doc(&tfile(id));
            d.log(arg(1));
            save(&tfile(id), &d);
        }
        "note" => {
            let id = need(arg(0));
            if arg(1).is_empty() {
                die("empty note");
            }
            clean(arg(1));
            let mut d = read_doc(&tfile(id));
            match d.l.iter().position(|x| x == "## Log") {
                Some(p) => {
                    d.l.insert(p, String::new());
                    d.l.insert(p, arg(1).to_string());
                }
                None => d.l.push(arg(1).to_string()),
            }
            d.squeeze();
            save(&tfile(id), &d);
        }
        "done" => {
            let id = need(arg(0));
            let mut d = read_doc(&tfile(id));
            let rp = d.get("repeat");
            if !rp.is_empty() {
                clean(arg(1));
                let (n, u) = rp.split_once(' ').unwrap_or(("0", "day"));
                let n: i64 = n.parse().unwrap_or(0);
                let t = today_days();
                let nx = fmt_date(if u.starts_with("month") {
                    add_months(t, n)
                } else if u.starts_with("week") {
                    t + 7 * n
                } else {
                    t + n
                });
                d.put("scheduled", &nx);
                d.log(&format!("done, next {}{}", nx, if arg(1).is_empty() { String::new() } else { format!(": {}", arg(1)) }));
            } else {
                status_mut(&mut d, "done", arg(1));
            }
            save(&tfile(id), &d);
        }
        "cancel" | "wait" | "start" => {
            let id = need(arg(0));
            let (st, txt) = match cmd {
                "cancel" => ("cancelled", arg(1)),
                "start" => ("next", ""),
                _ => {
                    if arg(1).is_empty() {
                        die("wait needs a reason");
                    }
                    ("wait", arg(1))
                }
            };
            let mut d = read_doc(&tfile(id));
            status_mut(&mut d, st, txt);
            save(&tfile(id), &d);
        }
        "show" => {
            let id = need(arg(0));
            out(&String::from_utf8_lossy(&fs::read(tfile(id)).unwrap_or_default()));
        }
        "list" => {
            let mut all_flag = false;
            let mut filt: Vec<(String, String)> = vec![];
            for x in rest {
                if x == "--all" {
                    all_flag = true;
                } else {
                    let (k, v) = x.split_once('=').unwrap_or_else(|| die(&format!("expected key=value filter, got {}", x)));
                    filt.push((k.to_string(), v.to_string()));
                }
            }
            let (ids, m) = load_all();
            let mut o = String::new();
            for id in ids {
                let d = match m.get(&id) {
                    Some(d) => d,
                    None => continue,
                };
                if !all_flag && !is_open(&d.get("status")) {
                    continue;
                }
                let ok = filt.iter().all(|(k, v)| {
                    if k == "tag" {
                        format!(",{},", d.get("tags")).contains(&format!(",{},", v))
                    } else {
                        d.get(k) == *v
                    }
                });
                if ok {
                    o.push_str(&row(id, d));
                    o.push('\n');
                }
            }
            out(&o);
        }
        "next" => {
            let n_s = if rest.is_empty() { "10" } else { arg(0) };
            if !(n_s.len() >= 1 && n_s.len() <= 4 && n_s.bytes().all(|b| b.is_ascii_digit())) {
                die(&format!("bad count {}", n_s));
            }
            let n: usize = n_s.parse().unwrap();
            let now = now_naive();
            let (ids, m) = load_all();
            let mut rows: Vec<(i64, String, i32, u32, String)> = vec![];
            for id in ids {
                let d = match m.get(&id) {
                    Some(d) => d,
                    None => continue,
                };
                let st = d.get("status");
                if st != "todo" && st != "next" {
                    continue;
                }
                let ds = dlsec(&d.get("deadline")).unwrap_or(9999999999);
                let pr = { let p = d.get("priority"); if p.is_empty() { "B".to_string() } else { p } };
                let nx = if st == "next" { 0 } else { 1 };
                let line = format!("{} {} {} {:04}", ds, pr, nx, id);
                rows.push((ds, pr, nx, id, line));
            }
            rows.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.cmp(&y.1)).then(x.2.cmp(&y.2)).then_with(|| x.4.cmp(&y.4)));
            let mut o = String::new();
            for (ds, _, _, id, _) in rows.into_iter().take(n) {
                let d = &m[&id];
                let mut flag = String::new();
                if ds != 9999999999 {
                    let left = (ds - now) / 3600;
                    let efh: i64 = d.get("effort").split(':').next().and_then(|h| h.parse().ok()).unwrap_or(0);
                    if left < 0 {
                        flag = "  OVERDUE".into();
                    } else if efh > 0 && efh >= left {
                        flag = format!("  AT RISK ({}h effort, {}h left)", efh, left);
                    } else {
                        flag = format!("  ({}h left)", left);
                    }
                }
                let bl = blockers(d, &m);
                if !bl.is_empty() {
                    flag.push_str(&format!("  BLOCKED by {}", bl.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(",")));
                }
                o.push_str(&format!("{}{}\n", row(id, d), flag));
            }
            out(&o);
        }
        "check" => {
            let (ids, m) = load_all();
            let mut o = String::new();
            let mut probs = 0;
            for id in ids {
                let d = match m.get(&id) {
                    Some(d) => d,
                    None => continue,
                };
                if !is_open(&d.get("status")) {
                    continue;
                }
                let dd = d.get("deadline");
                let ds = dlsec(&dd);
                for b in blockers(d, &m) {
                    let bd = m[&b].get("deadline");
                    let bt = m[&b].get("title");
                    if bd.is_empty() {
                        if dd.is_empty() {
                            continue;
                        }
                        o.push_str(&format!("UNDATED  task {} \"{}\" has no deadline but blocks task {} due {}\n", b, bt, id, dd));
                        probs += 1;
                    } else if let (Some(ds), Some(bs)) = (ds, dlsec(&bd)) {
                        if bs >= ds {
                            o.push_str(&format!("LATE     task {} due {} blocks task {} due {}\n", b, bd, id, dd));
                            probs += 1;
                        }
                    }
                }
            }
            if probs == 0 {
                o.push_str("no chain problems\n");
            }
            out(&o);
        }
        "notes" => {
            let id = need(arg(0));
            let d = read_doc(&tfile(id));
            let mut o = String::new();
            for (n, (_, t)) in d.notes().iter().enumerate() {
                o.push_str(&format!("{}  {}\n", n + 1, t));
            }
            out(&o);
        }
        "editnote" | "unnote" => {
            let id = need(arg(0));
            let n = match arg(1) {
                s if s.len() >= 1 && s.len() <= 4 && s.bytes().all(|b| b.is_ascii_digit()) && s.parse::<usize>().unwrap() > 0 => s.parse::<usize>().unwrap(),
                s => die(&format!("bad note number {}", s)),
            };
            if cmd == "editnote" {
                if arg(2).is_empty() {
                    die("empty note");
                }
                clean(arg(2));
            }
            let mut d = read_doc(&tfile(id));
            let notes = d.notes();
            if n > notes.len() {
                die(&format!("no note {}", n));
            }
            let idx = notes[n - 1].0;
            if cmd == "editnote" {
                d.l[idx] = arg(2).to_string();
            } else {
                d.l.remove(idx);
            }
            d.squeeze();
            d.log(&format!("{} {}", cmd, arg(1)));
            save(&tfile(id), &d);
        }
        "find" => {
            let q = arg(0);
            if q.is_empty() {
                die("empty search");
            }
            clean(q);
            let all_flag = arg(1) == "--all";
            let ql = q.to_lowercase();
            let (ids, m) = load_all();
            let mut o = String::new();
            for id in ids {
                let d = match m.get(&id) {
                    Some(d) => d,
                    None => continue,
                };
                let mut hay = vec![d.get("title")];
                if let Some(close) = d.fm_close() {
                    for line in &d.l[close + 1..] {
                        if line == "## Log" {
                            break;
                        }
                        hay.push(line.clone());
                    }
                }
                if !hay.iter().any(|h| h.to_lowercase().contains(&ql)) {
                    continue;
                }
                if all_flag || is_open(&d.get("status")) {
                    o.push_str(&row(id, d));
                    o.push('\n');
                }
            }
            out(&o);
        }
        "tree" => {
            let root_id = need(arg(0));
            let all_flag = arg(1) == "--all";
            let (ids, m) = load_all();
            fn walk(id: u32, depth: usize, all_flag: bool, ids: &[u32], m: &HashMap<u32, Doc>, o: &mut String) {
                if depth >= 20 {
                    return;
                }
                let d = match m.get(&id) {
                    Some(d) => d,
                    None => return,
                };
                o.push_str(&" ".repeat(depth * 2));
                o.push_str(&row(id, d));
                o.push('\n');
                for &c in ids {
                    if let Some(cd) = m.get(&c) {
                        if cd.get("parent") == id.to_string() && (all_flag || is_open(&cd.get("status"))) {
                            walk(c, depth + 1, all_flag, ids, m, o);
                        }
                    }
                }
            }
            let mut o = String::new();
            walk(root_id, 0, all_flag, &ids, &m, &mut o);
            out(&o);
        }
        "" | "-h" | "--help" | "help" => out(USAGE),
        _ => {
            eprint!("{}", USAGE);
            die(&format!("unknown command {}", cmd));
        }
    }
}
