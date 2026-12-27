//! Turning `heimdal.yaml` into `heimdal.lua`.
//!
//! The text is translated line by line, which keeps comments and layout. That
//! covers ordinary block-style YAML; for anything else the parsed config is
//! written out instead. The caller checks the result against the original.

use crate::lua_config::quote;
use serde_yaml_ng::Value;

const HEADER: &str =
    "-- heimdal's config. It is a program: use variables, `if` and loops freely.\n";

/// Translate `yaml` with its comments, or `None` if it has a construct this
/// doesn't handle.
pub fn with_comments(yaml: &str) -> Option<String> {
    let lines: Vec<&str> = yaml.lines().collect();
    let mut t = Translator {
        lines,
        next: 0,
        open: vec![Open {
            indent: 0,
            list: false,
        }],
        out: format!("{HEADER}return {{\n"),
    };
    while t.next < t.lines.len() {
        t.line()?;
    }
    while !t.open.is_empty() {
        t.close();
    }
    Some(t.out)
}

/// Write `value`, the whole parsed config, as Lua. Comments are not in it.
pub fn without_comments(value: &Value) -> Option<String> {
    Some(format!("{HEADER}return {}\n", literal(value, Some(0))?))
}

/// A table being written.
struct Open {
    /// Column of its entries in the YAML.
    indent: usize,
    list: bool,
}

struct Translator<'a> {
    lines: Vec<&'a str>,
    next: usize,
    open: Vec<Open>,
    out: String,
}

impl Translator<'_> {
    fn write(&mut self, text: &str) {
        self.out.push_str(&"  ".repeat(self.open.len()));
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn close(&mut self) {
        self.open.pop();
        if self.open.is_empty() {
            self.out.push_str("}\n");
        } else {
            self.write("},");
        }
    }

    /// Indent and text of the next line with content.
    fn peek(&self) -> Option<(usize, &str)> {
        self.lines[self.next..].iter().find_map(|l| {
            let text = l.trim_start();
            (!text.is_empty() && !text.starts_with('#')).then_some((l.len() - text.len(), text))
        })
    }

    fn line(&mut self) -> Option<()> {
        let line = self.lines[self.next];
        let text = line.trim();
        if text.contains('\t') || line.starts_with("---") || line.starts_with("...") {
            return None;
        }
        if text.is_empty() || text.starts_with('#') {
            // Comments belong with what follows them.
            if let Some((indent, next)) = self.peek() {
                let is_item = is_item(next);
                self.close_until(indent, is_item);
            }
            self.next += 1;
            match text.strip_prefix('#') {
                Some(c) => self.write(&format!("--{c}")),
                None => self.out.push('\n'),
            }
            return Some(());
        }
        let indent = line.len() - line.trim_start().len();
        self.next += 1;
        self.close_until(indent, is_item(text));
        let top = self.open.last()?;
        if top.indent != indent || top.list != is_item(text) {
            return None;
        }
        self.entry(indent, text)
    }

    /// Close the tables that an entry at `indent` is no longer part of.
    fn close_until(&mut self, indent: usize, is_item: bool) {
        while let Some(top) = self.open.last() {
            // A list may sit at the same column as the key that holds it.
            let ended = top.indent > indent || (top.indent == indent && top.list && !is_item);
            if !ended || self.open.len() == 1 {
                break;
            }
            self.close();
        }
    }

    fn entry(&mut self, indent: usize, text: &str) -> Option<()> {
        if !is_item(text) {
            let (key, rest) = split_key(text)?;
            return self.value(indent, &format!("{key} = "), rest);
        }
        let rest = text[1..].trim_start();
        if split_key(rest).is_none() {
            return self.value(indent, "", rest);
        }
        // "- key: value" starts a table whose other fields line up with `key`.
        self.write("{");
        let column = indent + text.len() - rest.len();
        self.open.push(Open {
            indent: column,
            list: false,
        });
        self.entry(column, rest)
    }

    /// Write what follows a key or a list dash.
    fn value(&mut self, indent: usize, start: &str, text: &str) -> Option<()> {
        let (text, comment) = split_comment(text);
        let comment = comment.map_or(String::new(), |c| format!(" --{c}"));
        if text.starts_with(['|', '>']) {
            return self.block_text(indent, start, text, &comment);
        }
        if text.is_empty() {
            if let Some((child, next)) = self.peek() {
                let list = is_item(next);
                if child > indent || (child == indent && list && !start.is_empty()) {
                    self.write(&format!("{start}{{{comment}"));
                    self.open.push(Open {
                        indent: child,
                        list,
                    });
                    return Some(());
                }
            }
        }
        let value: Value = serde_yaml_ng::from_str(text).ok()?;
        if value.is_null() {
            // Unset. In a list there is no way to write that.
            (!start.is_empty()).then(|| self.write(&format!("-- {start}nil,{comment}")))
        } else {
            let value = literal(&value, None)?;
            self.write(&format!("{start}{value},{comment}"));
            Some(())
        }
    }

    /// A `|` or `>` text spanning the following lines.
    fn block_text(&mut self, indent: usize, start: &str, mark: &str, comment: &str) -> Option<()> {
        let mut yaml = format!("{mark}\n");
        while let Some(l) = self.lines.get(self.next) {
            let content = l.trim_start();
            if !content.is_empty() && l.len() - content.len() <= indent {
                break;
            }
            yaml.push_str(l);
            yaml.push('\n');
            self.next += 1;
        }
        let value: Value = serde_yaml_ng::from_str(&yaml).ok()?;
        let value = long_text(value.as_str()?);
        self.write(&format!("{start}{value},{comment}"));
        Some(())
    }
}

fn is_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

/// Split `key: rest`, returning the key as Lua writes it.
fn split_key(text: &str) -> Option<(String, &str)> {
    let end = match text.chars().next()? {
        q @ ('"' | '\'') => 2 + text[1..].find(q)?,
        '{' | '[' | '#' | '&' | '*' | '!' | '|' | '>' | '%' | '@' | '`' => return None,
        _ => text.find(':')?,
    };
    let rest = text[end..].trim_start().strip_prefix(':')?;
    if !(rest.is_empty() || rest.starts_with(' ')) {
        return None;
    }
    let key: Value = serde_yaml_ng::from_str(&text[..end]).ok()?;
    Some((lua_key(key.as_str()?), rest.trim_start()))
}

/// Split off a trailing comment, without its `#`.
fn split_comment(text: &str) -> (&str, Option<&str>) {
    let mut quote = None;
    let mut before = ' ';
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) if c == q && before != '\\' => quote = None,
            Some(_) => {}
            // Quotes only mean something at the start of a value.
            None if matches!(c, '"' | '\'') && matches!(before, ' ' | '[' | '{' | ',') => {
                quote = Some(c)
            }
            None if c == '#' && before == ' ' => {
                return (text[..i].trim_end(), Some(&text[i + 1..]))
            }
            None => {}
        }
        before = c;
    }
    (text.trim_end(), None)
}

fn lua_key(key: &str) -> String {
    const RESERVED: &str = " and break do else elseif end false for function goto if in local nil \
                            not or repeat return then true until while ";
    let word = key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && !key.is_empty()
        && !RESERVED.contains(&format!(" {key} "));
    if word {
        key.to_string()
    } else {
        format!("[{}]", quote(key))
    }
}

/// Text with line breaks reads better as `[[ ]]`.
fn long_text(text: &str) -> String {
    let plain = !text.contains("]]") && !text.ends_with(']') && !text.contains('\r');
    if plain && text.trim_end().contains('\n') {
        format!("[[\n{text}]]")
    } else {
        quote(text)
    }
}

/// `value` as Lua. On one line, or spread out at the given depth.
fn literal(value: &Value, depth: Option<usize>) -> Option<String> {
    let entries: Vec<String> = match value {
        Value::Bool(b) => return Some(b.to_string()),
        Value::Number(n) => return Some(n.to_string()),
        Value::String(s) => return Some(long_text(s)),
        Value::Null | Value::Tagged(_) => return None,
        Value::Sequence(items) => items
            .iter()
            .map(|v| literal(v, depth.map(|d| d + 1)))
            .collect::<Option<_>>()?,
        Value::Mapping(map) => map
            .iter()
            // Unset fields are simply left out.
            .filter(|(_, v)| !v.is_null())
            .map(|(k, v)| {
                let v = literal(v, depth.map(|d| d + 1))?;
                Some(format!("{} = {v}", lua_key(k.as_str()?)))
            })
            .collect::<Option<_>>()?,
    };
    Some(match depth {
        _ if entries.is_empty() => "{}".to_string(),
        None => format!("{{ {} }}", entries.join(", ")),
        Some(d) => {
            let pad = "  ".repeat(d + 1);
            let body: String = entries.iter().map(|e| format!("{pad}{e},\n")).collect();
            format!("{{\n{body}{}}}", "  ".repeat(d))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::HeimdalConfig;
    use std::path::Path;

    fn same(yaml: &str, lua: &str) {
        let from_yaml: HeimdalConfig = serde_yaml_ng::from_str(yaml).unwrap();
        let (from_lua, _, _) = crate::lua_config::load(lua, Path::new("/x/heimdal.lua"))
            .unwrap_or_else(|e| panic!("{e}\n{lua}"));
        assert_eq!(
            serde_yaml_ng::to_value(from_lua).unwrap(),
            serde_yaml_ng::to_value(from_yaml).unwrap(),
            "{lua}"
        );
    }

    const YAML: &str = r##"# my config
heimdal:
  version: "1"
  repo: git@github.com:me/dots.git # mine

profiles:
  # at the office
  work:
    extends: null
    dotfiles: []
    packages:
      homebrew:
      - git # list at the same column
      - python@3.14
      # java
      - 'temurin'
      apt: [a, "b # c", 'd']
      mas:
        - id: 42
          name: "Slack: chat"
        - { id: 7, name: X }
    hooks:
      post_apply:
        - echo "a # b"
        - command: |
            one
              two
          fail_on_error: false
    templates:
      -
        src: t
        dest: ~/t
        vars:
          end: x
          my-key: 'it''s'
  home-pc:
    extends: work
packages:
  common: [zsh]
"##;

    #[test]
    fn keeps_comments_and_meaning() {
        let lua = with_comments(YAML).unwrap();
        same(YAML, &lua);
        for expected in [
            "-- my config\n",
            "repo = \"git@github.com:me/dots.git\", -- mine\n",
            "  profiles = {\n    -- at the office\n    work = {\n",
            "\"git\", -- list at the same column\n",
            "          -- java\n          \"temurin\",\n",
            "-- extends = nil,\n",
            "[\"home-pc\"] = {\n",
            "command = [[\none\n  two\n]],\n",
            "[\"end\"] = \"x\",\n",
        ] {
            assert!(lua.contains(expected), "{expected:?} not in:\n{lua}");
        }
    }

    #[test]
    fn writes_the_parsed_config_when_the_layout_is_unusual() {
        for yaml in [
            "heimdal: { version: \"1\" }\nprofiles: { a: { packages: { apt: [x,\n y] } } }\n",
            "heimdal: {version: \"1\"}\nprofiles:\n  a: &a\n    ignore: [x]\n  b: *a\n",
        ] {
            assert!(with_comments(yaml).is_none(), "{yaml}");
            let value: Value = serde_yaml_ng::from_str(yaml).unwrap();
            same(yaml, &without_comments(&value).unwrap());
        }
        let value: Value = serde_yaml_ng::from_str(YAML).unwrap();
        same(YAML, &without_comments(&value).unwrap());
    }

    #[test]
    fn examples_convert() {
        for name in ["minimal", "full", "multi-platform"] {
            let path = format!("{}/examples/{name}.yaml", env!("CARGO_MANIFEST_DIR"));
            let yaml = std::fs::read_to_string(path).unwrap();
            same(&yaml, &with_comments(&yaml).expect(name));
        }
    }
}
