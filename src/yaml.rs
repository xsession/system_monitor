//! The part of YAML that project files need: maps, lists, words, numbers and comments. What it does
//! not know (anchors, tags, several documents) is refused with its line, never guessed.

use anyhow::{Result, bail, ensure};
use serde_json::{Map, Value};

pub fn write(v: &Value) -> String {
    let mut out = String::new();
    block(v, 0, &mut out);
    out
}

/// Words that some readers take for something else.
const TAKEN: [&str; 9] = ["null", "true", "false", "yes", "no", "on", "off", "y", "n"];

fn word(s: &str) -> String {
    let plain = s.starts_with(|c: char| c.is_ascii_alphabetic())
        && !s.ends_with(' ')
        && s.chars().all(|c| c.is_ascii_alphanumeric() || " _-./()+".contains(c))
        && !TAKEN.contains(&s.to_ascii_lowercase().as_str());
    // What JSON writes in quotes, YAML reads the same way.
    if plain { s.into() } else { Value::from(s).to_string() }
}

fn block(v: &Value, depth: usize, out: &mut String) {
    let pad = "  ".repeat(depth);
    match v {
        Value::Object(m) if !m.is_empty() => {
            for (k, v) in m {
                out.push_str(&format!("{pad}{}:", word(k)));
                inside(v, depth, out);
            }
        }
        Value::Array(a) if !a.is_empty() => {
            for v in a {
                let mut own = String::new();
                match v {
                    Value::Object(m) if !m.is_empty() => block(v, depth + 1, &mut own),
                    _ => own = format!("{pad}  {}\n", flat(v)),
                }
                out.push_str(&format!("{pad}- {}", &own[pad.len() + 2..]));
            }
        }
        _ => out.push_str(&format!("{pad}{}\n", flat(v))),
    }
}

fn inside(v: &Value, depth: usize, out: &mut String) {
    match v {
        Value::Object(m) if !m.is_empty() => {
            out.push('\n');
            block(v, depth + 1, out);
        }
        Value::Array(a) if !a.is_empty() => {
            // Short lists of numbers read better in one line.
            if a.iter().all(Value::is_number) {
                out.push_str(&format!(" {}\n", flat(v)));
            } else {
                out.push('\n');
                block(v, depth + 1, out);
            }
        }
        _ => out.push_str(&format!(" {}\n", flat(v))),
    }
}

fn flat(v: &Value) -> String {
    match v {
        Value::String(s) => word(s),
        Value::Array(a) => format!("[{}]", a.iter().map(flat).collect::<Vec<_>>().join(", ")),
        v => v.to_string(),
    }
}

pub fn read(text: &str) -> Result<Value> {
    ensure!(text.len() <= 4 << 20, "the file is too large");
    let mut r = Reader { lines: Vec::new(), at: 0 };
    for l in text.trim_start_matches('\u{feff}').lines() {
        let own = l.trim_start_matches(' ');
        r.lines.push((l.len() - own.len(), own.trim_end().to_string()));
    }
    if r.peek()?.is_some_and(|(_, l)| l == "---") {
        r.at += 1;
    }
    let v = r.node(0, 0)?;
    if r.peek()?.is_some() {
        return r.wrong("this does not belong here. Look at how far it is indented");
    }
    Ok(v)
}

struct Reader {
    lines: Vec<(usize, String)>,
    at: usize,
}

impl Reader {
    fn wrong<T>(&self, why: &str) -> Result<T> {
        bail!("line {}: {why}", self.at + 1)
    }

    /// The next line that says something.
    fn peek(&mut self) -> Result<Option<(usize, String)>> {
        while let Some((_, l)) = self.lines.get(self.at) {
            if l.starts_with('\t') {
                return self.wrong("indent with spaces, not with tabs");
            }
            if !l.is_empty() && !l.starts_with('#') {
                break;
            }
            self.at += 1;
        }
        Ok(self.lines.get(self.at).cloned())
    }

    /// A value whose lines begin at `least` or further in.
    fn node(&mut self, least: usize, depth: usize) -> Result<Value> {
        if depth > 40 {
            return self.wrong("too many levels");
        }
        let Some((indent, line)) = self.peek()?.filter(|(i, _)| *i >= least) else { return Ok(Value::Null) };
        if item(&line) {
            self.list(indent, depth)
        } else if self.key(&line)?.is_some() {
            self.map(indent, depth)
        } else {
            let v = self.scalar(&line)?;
            self.at += 1;
            Ok(v)
        }
    }

    fn list(&mut self, indent: usize, depth: usize) -> Result<Value> {
        let mut all = Vec::new();
        while let Some((i, line)) = self.peek()?.filter(|(i, l)| *i == indent && item(l)) {
            let rest = line[1..].trim_start();
            if rest.is_empty() || rest.starts_with('#') {
                self.at += 1;
            } else {
                // What follows the dash is a line of its own, further in.
                self.lines[self.at] = (i + line.len() - rest.len(), rest.to_string());
            }
            all.push(self.node(indent + 1, depth + 1)?);
        }
        Ok(all.into())
    }

    fn map(&mut self, indent: usize, depth: usize) -> Result<Value> {
        let mut all = Map::new();
        while let Some((_, line)) = self.peek()?.filter(|(i, l)| *i == indent && !item(l)) {
            let Some((key, rest)) = self.key(&line)? else { return self.wrong("a name with a colon is missing here") };
            if all.contains_key(&key) {
                return self.wrong(&format!("\"{key}\" is there twice"));
            }
            let v = if rest.is_empty() || rest.starts_with('#') {
                self.at += 1;
                match self.peek()? {
                    Some((i, l)) if i == indent && item(&l) => self.list(indent, depth + 1)?,
                    _ => self.node(indent + 1, depth + 1)?,
                }
            } else if rest == "|" {
                self.at += 1;
                self.text(indent)
            } else {
                let v = self.scalar(&rest)?;
                self.at += 1;
                v
            };
            all.insert(key, v);
        }
        Ok(Value::Object(all))
    }

    /// Lines that are taken as they are.
    fn text(&mut self, indent: usize) -> Value {
        let begin = self.at;
        while self.lines.get(self.at).is_some_and(|(i, l)| l.is_empty() || *i > indent) {
            self.at += 1;
        }
        let own = &self.lines[begin..self.at];
        let least = own.iter().filter(|(_, l)| !l.is_empty()).map(|(i, _)| *i).min().unwrap_or(0);
        let text: Vec<_> = own.iter().map(|(i, l)| format!("{}{l}", " ".repeat(i.saturating_sub(least)))).collect();
        Value::from(format!("{}\n", text.join("\n").trim_end()))
    }

    /// "name: rest", if the line is one.
    fn key(&self, line: &str) -> Result<Option<(String, String)>> {
        if line.starts_with(['"', '\'']) {
            let (key, rest) = self.quoted(line)?;
            let rest = rest.strip_prefix(':').filter(|r| r.is_empty() || r.starts_with(' '));
            return Ok(rest.map(|r| (key, r.trim_start().to_string())));
        }
        if line.starts_with(['[', '{']) {
            return Ok(None);
        }
        let end = line.find(": ").or_else(|| line.ends_with(':').then(|| line.len() - 1));
        let Some(end) = end.filter(|e| line.find(" #").is_none_or(|c| c > *e)) else { return Ok(None) };
        self.known(line)?;
        Ok(Some((line[..end].trim_end().into(), line[end + 1..].trim_start().into())))
    }

    fn known(&self, s: &str) -> Result<()> {
        if s.starts_with(['&', '*', '!', '|', '>', '%', '@', '`', '?']) {
            return self.wrong(&format!("put quotes around what begins with {}", &s[..1]));
        }
        Ok(())
    }

    fn quoted<'a>(&self, s: &'a str) -> Result<(String, &'a str)> {
        if let Some(own) = s.strip_prefix('\'') {
            let mut out = String::new();
            let mut rest = own;
            while let Some((a, b)) = rest.split_once('\'') {
                out += a;
                match b.strip_prefix('\'') {
                    Some(b) => {
                        out.push('\'');
                        rest = b;
                    }
                    None => return Ok((out, b)),
                }
            }
            return self.wrong("the quote is not closed in this line");
        }
        let mut stream = serde_json::Deserializer::from_str(s).into_iter::<String>();
        match stream.next() {
            Some(Ok(v)) => Ok((v, &s[stream.byte_offset()..])),
            _ => self.wrong("the text in quotes cannot be read"),
        }
    }

    fn scalar(&self, s: &str) -> Result<Value> {
        let (v, rest) = self.value(s, false, 0)?;
        if !rest.is_empty() && !rest.starts_with('#') {
            return self.wrong(&format!("\"{rest}\" does not belong here"));
        }
        Ok(v)
    }

    /// One value, and what comes after it. Inside of brackets, commas end a word.
    fn value<'a>(&self, s: &'a str, inner: bool, depth: usize) -> Result<(Value, &'a str)> {
        if depth > 40 {
            return self.wrong("too many levels");
        }
        if s.starts_with(['"', '\'']) {
            let (v, rest) = self.quoted(s)?;
            return Ok((v.into(), rest.trim_start()));
        }
        if let Some(own) = s.strip_prefix('[') {
            let (mut all, mut rest) = (Vec::new(), own.trim_start());
            while !rest.starts_with(']') {
                let (v, r) = self.value(rest, true, depth + 1)?;
                all.push(v);
                rest = self.after(r, ']')?;
            }
            return Ok((all.into(), rest[1..].trim_start()));
        }
        if let Some(own) = s.strip_prefix('{') {
            let (mut all, mut rest) = (Map::new(), own.trim_start());
            while !rest.starts_with('}') {
                let (key, r) = if rest.starts_with(['"', '\'']) {
                    let (k, r) = self.quoted(rest)?;
                    (k, r.trim_start().strip_prefix(':'))
                } else {
                    let (k, r) = rest.split_once(':').unwrap_or((rest, ""));
                    (k.trim_end().to_string(), Some(r))
                };
                let Some(r) = r else { return self.wrong("a colon is missing") };
                let (v, r) = self.value(r.trim_start(), true, depth + 1)?;
                if all.insert(key.clone(), v).is_some() {
                    return self.wrong(&format!("\"{key}\" is there twice"));
                }
                rest = self.after(r, '}')?;
            }
            return Ok((Value::Object(all), rest[1..].trim_start()));
        }
        self.known(s)?;
        let mut end = s.find(" #").unwrap_or(s.len());
        if inner {
            end = end.min(s.find([',', ']', '}']).unwrap_or(s.len()));
        }
        let (w, rest) = (s[..end].trim_end(), s[end..].trim_start());
        if inner && w.is_empty() {
            return self.wrong("a value is missing");
        }
        if w.contains(": ") {
            return self.wrong("put quotes around a text with a colon");
        }
        Ok((plain(w), rest))
    }

    fn after<'a>(&self, rest: &'a str, end: char) -> Result<&'a str> {
        if rest.starts_with(end) {
            return Ok(rest);
        }
        match rest.strip_prefix(',') {
            Some(r) => Ok(r.trim_start()),
            None => self.wrong(&format!("{end} is missing. A list in brackets must end in the same line")),
        }
    }
}

fn item(l: &str) -> bool {
    l == "-" || l.starts_with("- ")
}

fn plain(w: &str) -> Value {
    match w {
        "" | "~" | "null" | "Null" | "NULL" => return Value::Null,
        "true" | "True" | "TRUE" => return true.into(),
        "false" | "False" | "FALSE" => return false.into(),
        _ => {}
    }
    let digits = w.trim_start_matches(['+', '-']);
    let number = w.len() - digits.len() <= 1 && digits.starts_with(|c: char| c.is_ascii_digit() || c == '.');
    // 007 is a name, not a number.
    let number = number && !(digits.len() > 1 && digits.starts_with('0') && digits.as_bytes()[1].is_ascii_digit());
    if number {
        if let Ok(n) = w.trim_start_matches('+').parse::<i64>() {
            return n.into();
        }
        if let Some(n) = w.parse::<f64>().ok().filter(|n| n.is_finite()) {
            return n.into();
        }
    }
    w.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_is_written_is_read_back() {
        let v = json!({"name":"Idle: before # after","empty":[],"none":null,"nothing":{},"yes":"yes","n":"12","zero":"007","odd":"it's \"so\"\n\tüß","list":["*","- a","a/b",1.5,true,null,[1,[2]]],
            "runs":[{"test":"cpu","cores":[1,2],"in":{"a":95.0,"b":[{"c":1},{"d":"x y"}]}},{"test":"gpu"},{}],"-":"~","a: b":-3,"end ":" x "});
        let text = write(&v);
        assert_eq!(read(&text).unwrap(), v, "{text}");
        for v in [json!([]), json!("x"), json!([[1], [2, "a"]]), json!(null)] {
            assert_eq!(read(&write(&v)).unwrap(), v);
        }
    }

    #[test]
    fn what_people_write_is_understood() {
        let text = "---\n# mine\na:   1   # one\nb: it's fine\nurl: http://x/#y\nc:\n- 'it''s'\n-   x: 1\n    y: [a, 'b, c', {d: 2.5}]\n-\n  - 5\nd: |\n  one\n\n    two\n  # three\ne:\nf: {}\n";
        let want = json!({"a":1,"b":"it's fine","url":"http://x/#y","c":["it's",{"x":1,"y":["a","b, c",{"d":2.5}]},[5]],"d":"one\n\n  two\n# three\n","e":null,"f":{}});
        assert_eq!(read(text).unwrap(), want);
        assert_eq!(read("").unwrap(), Value::Null);
    }

    #[test]
    fn what_is_not_understood_is_refused_with_its_line() {
        for (text, line) in [
            ("a: 1\na: 2", 2),
            ("a: 1\n  b: 2", 2),
            ("a:\n\tb: 1", 2),
            ("a: *x", 1),
            ("a: &x 1", 1),
            ("a: >\n  x", 1),
            ("a: [1,\n  2]", 1),
            ("a: 'x", 1),
            ("a: \"x\" y", 1),
            ("a: b: c", 1),
            ("a: 1\nb", 2),
            ("- 1\nb: 2", 2),
            ("a: {b}", 1),
            ("a: !!int 3", 1),
            ("a: 1\n---\nb: 1", 2),
        ] {
            let e = read(text).unwrap_err().to_string();
            assert!(e.starts_with(&format!("line {line}:")), "{text:?}: {e}");
        }
        assert!(read(&"- ".repeat(5000)).is_err() && read(&format!("a: {}", "[".repeat(5000))).is_err());
    }
}
