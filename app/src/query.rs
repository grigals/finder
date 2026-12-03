//! The search language: text, wildcards, operators, modifiers and functions.
use crate::index::{fold, fold_into};
use chrono::{Datelike, Days, Local, Months, NaiveDate, NaiveDateTime, TimeZone};
use memchr::memmem::Finder;
use regex::bytes::{Regex, RegexBuilder};

#[derive(Clone, Copy, Default, PartialEq, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Opts {
    pub case: bool,
    pub word: bool,
    pub path: bool,
    pub diacritics: bool,
    pub regex: bool,
}

/// Which form of the text is compared.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Form {
    Fold,
    Exact,
    /// Case kept, accents removed.
    Strip,
    /// Case ignored, accents kept.
    Lower,
}

impl Form {
    pub fn of(o: &Opts) -> Form {
        match (o.case, o.diacritics) {
            (false, false) => Form::Fold,
            (true, true) => Form::Exact,
            (true, false) => Form::Strip,
            (false, true) => Form::Lower,
        }
    }
    pub fn apply(self, s: &str, out: &mut Vec<u8>) {
        match self {
            Form::Fold => fold_into(s, true, true, out),
            Form::Exact => out.extend_from_slice(s.as_bytes()),
            Form::Strip => fold_into(s, false, true, out),
            Form::Lower => fold_into(s, true, false, out),
        }
    }
    fn make(self, s: &str) -> Vec<u8> {
        let mut v = vec![];
        self.apply(s, &mut v);
        v
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Any,
    Start,
    End,
    Whole,
}

pub enum Pat {
    Sub {
        find: Box<Finder<'static>>,
        place: Place,
        word: bool,
    },
    Re(Box<Regex>),
}

pub struct Text {
    pub pat: Pat,
    pub form: Form,
    pub path: bool,
    /// For path searches: whether each folder's own path already matches.
    pub flags: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Size,
    Modified,
    Created,
    Len,
    Depth,
    Children,
}

pub enum Node {
    All,
    Nothing,
    And(Vec<Node>),
    Or(Vec<Node>),
    Not(Box<Node>),
    Text(Text),
    Exts(Vec<Vec<u8>>),
    Dir(bool),
    Root,
    Range(Field, Vec<(u64, u64)>),
    Attr(u32),
    /// Folded folder path; `true` = direct children only. Filled ids come from preparation.
    In {
        path: Vec<u8>,
        direct: bool,
        flags: Vec<bool>,
    },
    Empty,
    Dupe(DupeKind),
    Child(Vec<u8>, Vec<bool>),
    Content(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum DupeKind {
    Name,
    Size,
    /// Only together with everything else in the search, not as an alternative.
    Content,
}

pub struct Query {
    pub root: Node,
    pub limit: Option<usize>,
    /// Lower-cased pieces to highlight in names.
    pub marks: Vec<Vec<u8>>,
    pub error: Option<String>,
}

pub const AUDIO: &str = "aac;ac3;aif;aifc;aiff;amr;ape;au;cda;dts;flac;m3u;m3u8;m4a;m4b;m4p;mid;midi;mka;mp2;mp3;mpa;oga;ogg;opus;ra;rmi;snd;spc;voc;wav;wma;wpl;wv";
pub const ZIP: &str =
    "7z;ace;arj;bz2;cab;gz;gzip;iso;jar;lz;lzh;lzma;rar;r00;r01;tar;tbz;tgz;txz;xz;z;zip;zst";
pub const DOC: &str = "c;chm;cpp;csv;cxx;doc;docm;docx;dot;dotm;dotx;epub;h;hpp;htm;html;hxx;ini;java;lua;md;mht;mhtml;mobi;odp;ods;odt;one;pdf;potm;potx;ppam;pps;ppsm;ppsx;ppt;pptm;pptx;rtf;sldm;sldx;thmx;txt;vsd;wpd;wps;wri;xlam;xls;xlsb;xlsm;xlsx;xltm;xltx;xml;yaml;yml;json";
pub const EXE: &str =
    "appx;bat;cmd;com;cpl;exe;gadget;jse;msi;msix;msp;mst;pif;ps1;scr;vbe;vbs;wsf";
pub const PIC: &str = "ani;avif;bmp;cr2;dng;gif;heic;heif;ico;jfif;jpe;jpeg;jpg;nef;pcx;png;psd;raw;svg;tga;tif;tiff;webp;wmf;emf";
pub const VIDEO: &str = "3g2;3gp;3gp2;3gpp;amv;asf;asx;avi;bdmv;bik;divx;drc;dv;flc;fli;flic;flv;f4v;ivf;m1v;m2p;m2t;m2ts;m2v;m4v;mk3d;mkv;mod;mov;mp2v;mp4;mp4v;mpe;mpeg;mpg;mts;mxf;nsv;ogm;ogv;pva;qt;rm;rmvb;smk;swf;tod;tp;tpr;ts;vob;vp6;webm;wm;wmp;wmv";

pub fn exts(list: &str) -> Vec<Vec<u8>> {
    let mut v: Vec<Vec<u8>> = list
        .split(';')
        .map(|e| fold(e.trim().trim_start_matches(['*', '.'])))
        .collect();
    v.sort();
    v.dedup();
    v
}

struct Parser<'a> {
    s: &'a str,
    i: usize,
    opts: Opts,
    limit: Option<usize>,
    marks: Vec<Vec<u8>>,
    error: Option<String>,
    depth: usize,
}

pub fn parse(s: &str, opts: Opts) -> Query {
    let mut p = Parser {
        s,
        i: 0,
        opts,
        limit: None,
        marks: vec![],
        error: None,
        depth: 0,
    };
    let root = if opts.regex && !s.trim().is_empty() {
        p.regex(s, &opts)
    } else {
        let mut parts = vec![];
        loop {
            parts.push(p.and());
            if p.i >= p.s.len() {
                break;
            }
            p.i += 1; // a stray '>'
        }
        join(parts)
    };
    if misplaced(&root) {
        p.error = Some("dupecontent: can't be excluded or be one of several alternatives".into());
    }
    Query {
        root,
        limit: p.limit,
        marks: p.marks,
        error: p.error,
    }
}

fn join(mut v: Vec<Node>) -> Node {
    v.retain(|n| !matches!(n, Node::All));
    match v.len() {
        0 => Node::All,
        1 => v.pop().unwrap(),
        _ => Node::And(v),
    }
}

/// Whether only files with equal contents are wanted.
pub fn same_contents(n: &Node) -> bool {
    match n {
        Node::Dupe(DupeKind::Content) => true,
        Node::And(v) => v.iter().any(same_contents),
        _ => false,
    }
}

/// Whether that is asked for where it can't work: in an alternative or an exclusion.
fn misplaced(n: &Node) -> bool {
    fn any(n: &Node) -> bool {
        match n {
            Node::And(v) | Node::Or(v) => v.iter().any(any),
            Node::Not(n) => any(n),
            n => same_contents(n),
        }
    }
    match n {
        Node::And(v) => v.iter().any(misplaced),
        Node::Or(v) => v.iter().any(any),
        Node::Not(n) => any(n),
        _ => false,
    }
}

pub fn cost(n: &Node) -> u32 {
    match n {
        Node::All | Node::Nothing | Node::Dir(_) | Node::Attr(_) | Node::Root => 0,
        Node::Range(..) | Node::Empty => 1,
        Node::Exts(_) | Node::In { .. } => 2,
        Node::Text(t) => match (&t.pat, t.form == Form::Fold) {
            (Pat::Sub { .. }, true) => 3 + t.path as u32,
            (Pat::Sub { .. }, false) => 6,
            (Pat::Re(_), _) => 7 + t.path as u32,
        },
        Node::Dupe(_) | Node::Child(..) => 3,
        Node::Not(n) => cost(n),
        Node::And(v) | Node::Or(v) => v.iter().map(cost).max().unwrap_or(0) + 1,
        Node::Content(_) => 1000,
    }
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.s[self.i..].chars().next()
    }
    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if !c.is_whitespace() {
                break;
            }
            self.i += c.len_utf8();
        }
    }
    fn and(&mut self) -> Node {
        let mut v = vec![];
        loop {
            self.skip_ws();
            match self.peek() {
                None | Some('>') => break,
                Some('|') => {
                    self.i += 1;
                }
                _ => {
                    let n = self.or();
                    v.push(n);
                }
            }
        }
        v.retain(|n| !matches!(n, Node::All));
        v.sort_by_key(cost);
        join(v)
    }
    // OR binds tighter than AND: "a b|c" means a and (b or c).
    fn or(&mut self) -> Node {
        let mut v = vec![self.unary()];
        loop {
            let save = self.i;
            self.skip_ws();
            if self.peek() != Some('|') {
                self.i = save;
                break;
            }
            self.i += 1;
            self.skip_ws();
            if matches!(self.peek(), None | Some('>') | Some('|')) {
                continue;
            }
            v.push(self.unary());
        }
        if v.len() == 1 {
            v.pop().unwrap()
        } else {
            Node::Or(v)
        }
    }
    fn unary(&mut self) -> Node {
        self.depth += 1;
        let n = if self.depth > 100 {
            self.i = self.s.len();
            Node::Nothing
        } else {
            match self.peek() {
                Some('!') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.peek().is_none() {
                        Node::All
                    } else {
                        let marks = self.marks.len();
                        let n = self.unary();
                        self.marks.truncate(marks);
                        match n {
                            Node::All => Node::All,
                            n => Node::Not(Box::new(n)),
                        }
                    }
                }
                Some('<') => {
                    self.i += 1;
                    let n = self.and();
                    if self.peek() == Some('>') {
                        self.i += 1;
                    }
                    n
                }
                _ => {
                    let o = self.opts;
                    self.term(o, Place::Any)
                }
            }
        };
        self.depth -= 1;
        n
    }
    /// Reads a word; quotes keep spaces and operators. The flag says whether it was quoted.
    fn word(&mut self, is_value: bool) -> (String, bool) {
        let mut out = String::new();
        let mut quoted = false;
        if is_value {
            while let Some(c @ ('<' | '>' | '=')) = self.peek() {
                out.push(c);
                self.i += 1;
            }
        }
        let mut q = false;
        while let Some(c) = self.peek() {
            if c == '"' {
                q = !q;
                quoted = true;
                self.i += 1;
                continue;
            }
            if !q && (c.is_whitespace() || matches!(c, '|' | '<' | '>')) {
                break;
            }
            out.push(c);
            self.i += c.len_utf8();
        }
        (out, quoted)
    }
    fn prefix(&self) -> Option<&'a str> {
        let rest = &self.s[self.i..];
        let n = rest.find(|c: char| !c.is_ascii_alphabetic() && c != '-')?;
        (n >= 2 && rest[n..].starts_with(':')).then(|| &rest[..n])
    }
    fn term(&mut self, mut o: Opts, mut place: Place) -> Node {
        let mut and: Vec<Node> = vec![];
        loop {
            let Some(p) = self.prefix() else { break };
            let key = p.to_ascii_lowercase();
            let start = self.i;
            self.i += p.len() + 1;
            let macro_exts = match key.as_str() {
                "audio" => Some(AUDIO),
                "zip" => Some(ZIP),
                "doc" => Some(DOC),
                "exe" => Some(EXE),
                "pic" | "image" => Some(PIC),
                "video" => Some(VIDEO),
                _ => None,
            };
            if let Some(l) = macro_exts {
                and.push(Node::Exts(exts(l)));
                continue;
            }
            match key.as_str() {
                "case" => o.case = true,
                "nocase" => o.case = false,
                "path" => o.path = true,
                "nopath" => o.path = false,
                "diacritics" => o.diacritics = true,
                "nodiacritics" => o.diacritics = false,
                "ww" | "wholeword" => o.word = true,
                "noww" | "nowholeword" => o.word = false,
                "wfn" | "wholefilename" | "exact" => place = Place::Whole,
                "startwith" => place = Place::Start,
                "endwith" => place = Place::End,
                "file" | "files" => and.push(Node::Dir(false)),
                "folder" | "folders" => and.push(Node::Dir(true)),
                "root" => and.push(Node::Root),
                "empty" => and.push(Node::Empty),
                "dupe" | "namedupe" => and.push(Node::Dupe(DupeKind::Name)),
                "dupecontent" | "contentdupe" => and.push(Node::Dupe(DupeKind::Content)),
                "sizedupe" => and.push(Node::Dupe(DupeKind::Size)),
                "regex" => {
                    let w = self.regex_word();
                    let n = self.regex(&w, &o);
                    and.push(n);
                    return join(and);
                }
                _ => {
                    let (n, known) = self.function(&key, &o);
                    if known {
                        if let Some(n) = n {
                            and.push(n);
                        }
                        return join(and);
                    }
                    self.i = start;
                    break;
                }
            }
        }
        let (w, quoted) = self.word(false);
        if !w.is_empty() || quoted {
            let n = self.text(&w, &o, place, quoted);
            and.push(n);
        }
        join(and)
    }
    fn regex_word(&mut self) -> String {
        if self.peek() == Some('"') {
            return self.word(false).0;
        }
        let rest = &self.s[self.i..];
        let n = rest.find(char::is_whitespace).unwrap_or(rest.len());
        self.i += n;
        rest[..n].to_string()
    }
    fn regex(&mut self, w: &str, o: &Opts) -> Node {
        if w.is_empty() {
            return Node::All;
        }
        match RegexBuilder::new(w)
            .case_insensitive(!o.case)
            .size_limit(8 << 20)
            .build()
        {
            Ok(r) => Node::Text(Text {
                pat: Pat::Re(Box::new(r)),
                form: Form::Exact,
                path: o.path || w.contains("\\\\"),
                flags: vec![],
            }),
            Err(_) => {
                self.error = Some("The regular expression isn't complete or valid".into());
                Node::Nothing
            }
        }
    }
    fn text(&mut self, w: &str, o: &Opts, place: Place, quoted: bool) -> Node {
        if w.is_empty() {
            return Node::All;
        }
        let w = &w.replace('/', "\\");
        let path = o.path || w.contains('\\');
        let form = Form::of(o);
        let pat = form.make(w);
        if w.contains(['*', '?']) {
            // A lone * matches everything.
            if w.chars().all(|c| c == '*') {
                return Node::All;
            }
            let t = String::from_utf8_lossy(&pat).into_owned();
            let mut re = String::from("(?s)");
            // A path wildcard may start anywhere; a name wildcard covers the whole name.
            if !path || matches!(place, Place::Whole | Place::Start) {
                re.push('^');
            }
            for c in t.chars() {
                match c {
                    '*' => re.push_str(".*"),
                    '?' => re.push('.'),
                    c => re.push_str(&regex::escape(&c.to_string())),
                }
            }
            re.push('$');
            for part in fold(w).split(|c| matches!(c, b'*' | b'?' | b'\\')) {
                if !part.is_empty() {
                    self.marks.push(part.to_vec());
                }
            }
            if !path && let Some(ext) = t.strip_prefix('*').filter(|e| !e.contains(['*', '?'])) {
                let f = Finder::new(ext.as_bytes()).into_owned();
                return Node::Text(Text {
                    pat: Pat::Sub {
                        find: Box::new(f),
                        place: Place::End,
                        word: false,
                    },
                    form,
                    path,
                    flags: vec![],
                });
            }
            return match RegexBuilder::new(&re).build() {
                Ok(r) => Node::Text(Text {
                    pat: Pat::Re(Box::new(r)),
                    form,
                    path,
                    flags: vec![],
                }),
                Err(_) => Node::Nothing,
            };
        }
        if let Some(m) = fold(w)
            .rsplit(|c| *c == b'\\')
            .next()
            .filter(|m| !m.is_empty())
        {
            self.marks.push(m.to_vec());
        }
        let _ = quoted;
        let f = Finder::new(&pat).into_owned();
        Node::Text(Text {
            pat: Pat::Sub {
                find: Box::new(f),
                place,
                word: o.word,
            },
            form,
            path,
            flags: vec![],
        })
    }
    fn function(&mut self, key: &str, o: &Opts) -> (Option<Node>, bool) {
        let known = matches!(
            key,
            "ext"
                | "size"
                | "dm"
                | "datemodified"
                | "dc"
                | "datecreated"
                | "len"
                | "depth"
                | "parents"
                | "parent"
                | "infolder"
                | "in"
                | "nosubfolders"
                | "ancestor"
                | "attrib"
                | "attributes"
                | "child"
                | "childcount"
                | "content"
                | "count"
                | "rc"
                | "recentchange"
        );
        if !known {
            return (None, false);
        }
        let (v, _) = self.word(true);
        if v.is_empty() && key != "ext" {
            return (None, true);
        }
        let mut range = |f: Field, r: Option<Vec<(u64, u64)>>| match r {
            Some(r) => Node::Range(f, r),
            None => {
                self.error = Some(format!("\"{key}:{v}\" isn't understood"));
                Node::Nothing
            }
        };
        let folder = |v: &str| {
            let mut p = fold(&v.replace('/', "\\"));
            while p.last() == Some(&b'\\') {
                p.pop();
            }
            p
        };
        let n = match key {
            "ext" => Node::Exts(exts(&v)),
            "size" => range(Field::Size, ranges(&v, size)),
            "dm" | "datemodified" | "rc" | "recentchange" => {
                range(Field::Modified, ranges(&v, date))
            }
            "dc" | "datecreated" => range(Field::Created, ranges(&v, date)),
            "len" => range(Field::Len, ranges(&v, number)),
            "depth" | "parents" => range(Field::Depth, ranges(&v, number)),
            "childcount" => range(Field::Children, ranges(&v, number)),
            "parent" | "infolder" | "nosubfolders" => Node::In {
                path: folder(&v),
                direct: true,
                flags: vec![],
            },
            "in" | "ancestor" => Node::In {
                path: folder(&v),
                direct: false,
                flags: vec![],
            },
            "attrib" | "attributes" => {
                let mut mask = 0;
                for c in v.to_ascii_uppercase().chars() {
                    mask |= match c {
                        'R' => 1,
                        'H' => 2,
                        'S' => 4,
                        'D' => 0x10,
                        'A' => 0x20,
                        'N' => 0x80,
                        'T' => 0x100,
                        'P' => 0x200,
                        'L' => 0x400,
                        'C' => 0x800,
                        'O' => 0x1000,
                        'I' => 0x2000,
                        'E' => 0x4000,
                        _ => return (Some(Node::Nothing), true),
                    };
                }
                Node::Attr(mask)
            }
            "child" => Node::Child(fold(&v), vec![]),
            "content" => Node::Content(if o.case {
                v.into_bytes()
            } else {
                v.to_lowercase().into_bytes()
            }),
            "count" => {
                self.limit = v.parse().ok().or(self.limit);
                return (None, true);
            }
            _ => return (None, false),
        };
        (Some(n), true)
    }
}

/// `a;b`, `a..b`, `>a`, `>=a`, `<a`, `<=a`, `=a`, `a`.
fn ranges(v: &str, f: fn(&str) -> Option<(u64, u64)>) -> Option<Vec<(u64, u64)>> {
    v.split(';')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let empty = (1, 0);
            Some(if let Some(x) = p.strip_prefix(">=") {
                (f(x)?.0, u64::MAX)
            } else if let Some(x) = p.strip_prefix('>') {
                f(x)?.1.checked_add(1).map_or(empty, |a| (a, u64::MAX))
            } else if let Some(x) = p.strip_prefix("<=") {
                (0, f(x)?.1)
            } else if let Some(x) = p.strip_prefix('<') {
                f(x)?.0.checked_sub(1).map_or(empty, |b| (0, b))
            } else if let Some((a, b)) = p.split_once("..") {
                let lo = if a.is_empty() { 0 } else { f(a)?.0 };
                let hi = if b.is_empty() { u64::MAX } else { f(b)?.1 };
                (lo, hi)
            } else {
                f(p.trim_start_matches('='))?
            })
        })
        .collect()
}

fn number(v: &str) -> Option<(u64, u64)> {
    v.parse().ok().map(|n| (n, n))
}

fn size(v: &str) -> Option<(u64, u64)> {
    let l = v.to_ascii_lowercase();
    const K: u64 = 1024;
    const M: u64 = K * K;
    Some(match l.as_str() {
        "empty" => (0, 0),
        "tiny" => (1, 10 * K),
        "small" => (10 * K + 1, 100 * K),
        "medium" => (100 * K + 1, M),
        "large" => (M + 1, 16 * M),
        "huge" => (16 * M + 1, 128 * M),
        "gigantic" => (128 * M + 1, u64::MAX),
        _ => {
            let n = l
                .find(|c: char| !c.is_ascii_digit() && c != '.')
                .unwrap_or(l.len());
            let unit = match &l[n..] {
                "" | "b" => 1,
                "k" | "kb" => K,
                "m" | "mb" => M,
                "g" | "gb" => M * K,
                "t" | "tb" => M * M,
                _ => return None,
            };
            if unit == 1 || !l[..n].contains('.') {
                let a = l[..n].parse::<u64>().ok()?.checked_mul(unit)?;
                // "1mb" covers everything shown as 1 MB.
                (a, a.saturating_add(unit - 1))
            } else {
                let a = (l[..n].parse::<f64>().ok()? * unit as f64) as u64;
                (a, a)
            }
        }
    })
}

fn unix(d: NaiveDateTime) -> u64 {
    Local
        .from_local_datetime(&d)
        .earliest()
        .map_or_else(|| d.and_utc().timestamp(), |t| t.timestamp())
        .max(0) as u64
}
fn days(a: NaiveDate, b: NaiveDate) -> (u64, u64) {
    (
        unix(a.and_hms_opt(0, 0, 0).unwrap()),
        unix(b.and_hms_opt(0, 0, 0).unwrap()).saturating_sub(1),
    )
}

fn date(v: &str) -> Option<(u64, u64)> {
    date_at(v, Local::now().naive_local())
}

fn date_at(v: &str, now: NaiveDateTime) -> Option<(u64, u64)> {
    let l = v.to_ascii_lowercase();
    let today = now.date();
    let one = Days::new(1);
    let month = |y: i32, m: u32| -> Option<(u64, u64)> {
        let a = NaiveDate::from_ymd_opt(y, m, 1)?;
        Some(days(a, a.checked_add_months(Months::new(1))?))
    };
    match l.as_str() {
        "today" => return Some(days(today, today.checked_add_days(one)?)),
        "yesterday" => return Some(days(today.checked_sub_days(one)?, today)),
        "tomorrow" => {
            return Some(days(
                today.checked_add_days(one)?,
                today.checked_add_days(Days::new(2))?,
            ));
        }
        _ => {}
    }
    const MONTHS: [&str; 12] = [
        "january",
        "february",
        "march",
        "april",
        "may",
        "june",
        "july",
        "august",
        "september",
        "october",
        "november",
        "december",
    ];
    if l.len() >= 3
        && let Some(m) = MONTHS.iter().position(|n| *n == l || n[..3] == l)
    {
        return month(today.year(), m as u32 + 1);
    }
    for (p, back) in [
        ("this", 0),
        ("current", 0),
        ("last", 1),
        ("past", 1),
        ("prev", 1),
        ("previous", 1),
    ] {
        let Some(r) = l.strip_prefix(p) else { continue };
        let week =
            today.checked_sub_days(Days::new(today.weekday().num_days_from_monday() as u64))?;
        match r {
            "week" => {
                let a = week.checked_sub_days(Days::new(7 * back))?;
                return Some(days(a, a.checked_add_days(Days::new(7))?));
            }
            "month" => {
                let a = today
                    .with_day(1)?
                    .checked_sub_months(Months::new(back as u32))?;
                return month(a.year(), a.month());
            }
            "year" => {
                let y = today.year() - back as i32;
                return Some(days(
                    NaiveDate::from_ymd_opt(y, 1, 1)?,
                    NaiveDate::from_ymd_opt(y + 1, 1, 1)?,
                ));
            }
            "day" => {
                return Some(days(
                    today.checked_sub_days(Days::new(back))?,
                    today
                        .checked_add_days(one)?
                        .checked_sub_days(Days::new(back))?,
                ));
            }
            _ if back == 1 => {
                // last7days, past2hours...
                let n = r.find(|c: char| !c.is_ascii_digit())?;
                let count = if n == 0 {
                    1
                } else {
                    r[..n].parse::<u64>().ok()?
                };
                let secs = match r[n..].trim_end_matches('s') {
                    "second" | "sec" => 1,
                    "minute" | "min" => 60,
                    "hour" => 3600,
                    "day" => 86400,
                    "week" => 7 * 86400,
                    "month" => 30 * 86400,
                    "year" => 365 * 86400,
                    _ => continue,
                };
                let t = unix(now);
                return Some((t.saturating_sub(count.saturating_mul(secs)), t));
            }
            _ => {}
        }
    }
    let parts: Vec<&str> = l.split(['-', '/', '.']).collect();
    let nums: Option<Vec<u32>> = parts.iter().map(|p| p.parse().ok()).collect();
    match nums?[..] {
        [y] if parts[0].len() == 4 => Some(days(
            NaiveDate::from_ymd_opt(y as i32, 1, 1)?,
            NaiveDate::from_ymd_opt(y as i32 + 1, 1, 1)?,
        )),
        [y, m] if parts[0].len() == 4 => month(y as i32, m),
        [m, y] if parts[1].len() == 4 => month(y as i32, m),
        [a, b, c] => {
            let d = if parts[0].len() == 4 {
                NaiveDate::from_ymd_opt(a as i32, b, c)?
            } else if parts[2].len() == 4 && l.contains('.') || a > 12 {
                NaiveDate::from_ymd_opt(c as i32, b, a)?
            } else if parts[2].len() == 4 {
                // Day first or month first, as this PC writes dates.
                if crate::shell::day_first() {
                    NaiveDate::from_ymd_opt(c as i32, b, a)?
                } else {
                    NaiveDate::from_ymd_opt(c as i32, a, b)?
                }
            } else {
                return None;
            };
            Some(days(d, d.checked_add_days(one)?))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_and_ranges() {
        assert_eq!(ranges(">1kb", size), Some(vec![(2048, u64::MAX)]));
        assert_eq!(ranges(">=1kb", size), Some(vec![(1024, u64::MAX)]));
        assert_eq!(
            ranges("1kb..2kb;empty", size),
            Some(vec![(1024, 3071), (0, 0)])
        );
        assert_eq!(ranges("<0", number), Some(vec![(1, 0)]));
        assert_eq!(ranges("lots", size), None);
        assert!(size("99999999999999999999tb").is_none());
    }
    #[test]
    fn dates() {
        let now = NaiveDate::from_ymd_opt(2026, 3, 4)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap();
        let d = |y, m, d| {
            unix(
                NaiveDate::from_ymd_opt(y, m, d)
                    .unwrap()
                    .and_hms_opt(0, 0, 0)
                    .unwrap(),
            )
        };
        assert_eq!(
            date_at("today", now),
            Some((d(2026, 3, 4), d(2026, 3, 5) - 1))
        );
        assert_eq!(
            date_at("lastmonth", now),
            Some((d(2026, 2, 1), d(2026, 3, 1) - 1))
        );
        assert_eq!(
            date_at("thisweek", now),
            Some((d(2026, 3, 2), d(2026, 3, 9) - 1))
        );
        assert_eq!(
            date_at("2025-12", now),
            Some((d(2025, 12, 1), d(2026, 1, 1) - 1))
        );
        assert_eq!(
            date_at("last2hours", now),
            Some((unix(now) - 7200, unix(now)))
        );
        assert_eq!(date_at("rubbish", now), None);
        assert_eq!(date_at("last", now), None);
    }
    #[test]
    fn never_panics() {
        for s in [
            "",
            "|",
            "!",
            "<",
            ">",
            "<<>",
            "a|",
            "size:>",
            "ext:",
            "\"",
            "regex:(",
            "é:ü",
            "!!a",
            "a||b",
            "dm:2024-13",
            "<a|b> !c",
            "count:x",
            "attrib:?",
            "🙂|🙂",
            "last:",
            "dm:last5",
            "dm:é",
        ] {
            parse(s, Opts::default());
            parse(
                s,
                Opts {
                    regex: true,
                    ..Default::default()
                },
            );
        }
        parse(&"<".repeat(5000), Opts::default());
        parse(&"!".repeat(5000), Opts::default());
    }
    #[test]
    fn limits_marks_and_errors() {
        let q = parse("Report count:25", Opts::default());
        assert_eq!(q.limit, Some(25));
        assert_eq!(q.marks, vec![b"report".to_vec()]);
        assert!(q.error.is_none());
        assert!(parse("!secret", Opts::default()).marks.is_empty());
        assert!(parse("size:lots", Opts::default()).error.is_some());
        assert!(parse("regex:(", Opts::default()).error.is_some());
    }
    #[test]
    fn extension_lists() {
        assert_eq!(
            exts("*.TXT;.md; txt"),
            vec![b"md".to_vec(), b"txt".to_vec()]
        );
        assert!(matches!(parse("*", Opts::default()).root, Node::All));
        assert!(matches!(parse("pic:", Opts::default()).root, Node::Exts(_)));
    }
}
