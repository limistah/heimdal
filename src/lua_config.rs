//! `heimdal.lua`: the config as a program.
//!
//! The file returns a table with the same keys as `heimdal.yaml`. Loading it
//! only computes that table. It runs in a sandbox that can look at the machine
//! and the dotfiles repo but not change anything, so commands that merely read
//! the config, such as `heimdal status`, stay free of side effects.

use crate::config::HeimdalConfig;
use mlua::{Function, HookTriggers, Lua, LuaOptions, LuaSerdeExt, StdLib, Table, Value, VmState};
use serde_yaml_ng::Value as Yaml;
use std::collections::HashSet;
use std::path::{Component, Path};

const MEMORY_LIMIT: usize = 64 * 1024 * 1024;
/// Roughly a second or less of computing, far more than any config needs.
const MAX_INSTRUCTIONS: u32 = 50_000_000;
const MAX_DEPTH: usize = 32;

/// A loaded `heimdal.lua`, kept so that its hook functions can be called.
pub struct Program {
    pub(crate) lua: Lua,
    pub(crate) hooks: Vec<Function>,
}

/// Run the config in `text`. Returns the config, the table it came from with
/// every key the user wrote, for finding typos, and the program itself.
pub fn load(text: &str, path: &Path) -> anyhow::Result<(HeimdalConfig, Yaml, Program)> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let dir = path.parent().unwrap_or(Path::new("."));
    let lua = sandbox(dir).map_err(|e| anyhow::anyhow!("{}", message(&e)))?;
    limit_time(&lua);

    let value: Value = lua
        .load(text)
        .set_name(format!("@{name}"))
        // Never bytecode, which can crash the interpreter.
        .set_mode(mlua::ChunkMode::Text)
        .eval()
        .map_err(|e| anyhow::anyhow!("{}", message(&e)))?;
    let Value::Table(table) = value else {
        anyhow::bail!(
            "{name} must end with `return {{ ... }}`, but it returned {}",
            value.type_name()
        );
    };
    let mut hooks = Vec::new();
    let (table, raw) = clean(&lua, &table, "", 0, &mut hooks)?;
    let config =
        serde_path_to_error::deserialize(mlua::serde::Deserializer::new(Value::Table(table)))
            .map_err(|e| {
                let reason = message(e.inner());
                match e.path().to_string().as_str() {
                    "." => anyhow::anyhow!("{name}: {reason}"),
                    at => anyhow::anyhow!("{name}: {at}: {reason}"),
                }
            })?;
    // Hooks do real work, so the limits for loading don't apply to them.
    lua.remove_hook();
    lua.set_memory_limit(0)
        .map_err(|e| anyhow::anyhow!("{}", message(&e)))?;
    Ok((config, raw, Program { lua, hooks }))
}

fn sandbox(dir: &Path) -> mlua::Result<Lua> {
    let lua = Lua::new_with(
        StdLib::TABLE | StdLib::STRING | StdLib::MATH | StdLib::UTF8,
        LuaOptions::default(),
    )?;
    lua.set_memory_limit(MEMORY_LIMIT)?;
    let globals = lua.globals();
    // The base library comes with functions that read files or load code.
    for unsafe_fn in ["dofile", "loadfile", "load", "collectgarbage"] {
        globals.set(unsafe_fn, Value::Nil)?;
    }
    globals.set(
        "print",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            let tostring: Function = lua.globals().get("tostring")?;
            let parts = args
                .into_iter()
                .map(|v| tostring.call::<String>(v))
                .collect::<mlua::Result<Vec<_>>>()?;
            // stderr, so it can't end up in output meant for other programs.
            crate::progress::emit(&parts.join("\t"), true);
            Ok(())
        })?,
    )?;
    globals.set("heimdal", api(&lua, dir)?)?;
    Ok(lua)
}

/// The `heimdal` table available to the config.
fn api(lua: &Lua, dir: &Path) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("os", crate::utils::os_name())?;
    t.set("arch", std::env::consts::ARCH)?;
    t.set("hostname", crate::utils::hostname())?;
    t.set("username", whoami::username())?;
    t.set(
        "home",
        dirs::home_dir().map(|h| h.to_string_lossy().into_owned()),
    )?;
    t.set(
        "env",
        lua.create_function(|_, name: String| Ok(std::env::var(name).ok()))?,
    )?;
    let base = dir.to_owned();
    t.set(
        "exists",
        lua.create_function(move |_, path: String| {
            let path = crate::utils::expand_path(&path);
            Ok(base.join(path).exists())
        })?,
    )?;
    let base = dir.to_owned();
    t.set(
        "glob",
        lua.create_function(move |_, pattern: String| glob_in(&base, &pattern))?,
    )?;
    Ok(t)
}

/// Paths in the dotfiles repo matching `pattern`, relative to it and sorted.
fn glob_in(dir: &Path, pattern: &str) -> mlua::Result<Vec<String>> {
    let relative = Path::new(pattern)
        .components()
        .all(|c| matches!(c, Component::Normal(_) | Component::CurDir));
    if !relative {
        return Err(mlua::Error::runtime(format!(
            "heimdal.glob: '{pattern}' must be a path inside the dotfiles repo"
        )));
    }
    let full = format!(
        "{}/{pattern}",
        glob::Pattern::escape(&dir.to_string_lossy())
    );
    let found = glob::glob(&full)
        .map_err(|e| mlua::Error::runtime(format!("heimdal.glob: '{pattern}': {e}")))?;
    let mut out: Vec<String> = found
        .flatten()
        .filter_map(|p| p.strip_prefix(dir).ok().map(Path::to_owned))
        .filter(|p| !p.starts_with(".git") && !p.starts_with(".heimdal"))
        .filter(|p| !crate::config::FILE_NAMES.iter().any(|n| p == Path::new(n)))
        .filter(|p| p != Path::new("heimdal.yaml.bak"))
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    out.sort();
    Ok(out)
}

fn limit_time(lua: &Lua) {
    const STEP: u32 = 100_000;
    const TOO_LONG: &str = "the config ran for too long; is there an endless loop?";
    let steps = std::sync::atomic::AtomicU32::new(0);
    lua.set_hook(
        HookTriggers::new().every_nth_instruction(STEP),
        move |lua, _| {
            if steps.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < MAX_INSTRUCTIONS / STEP {
                return Ok(VmState::Continue);
            }
            // `pcall` can catch this error and carry on, so from here on every
            // single instruction fails, including those outside the `pcall`.
            lua.set_hook(HookTriggers::new().every_nth_instruction(1), |_, _| {
                Err(mlua::Error::runtime(TOO_LONG))
            });
            Err(mlua::Error::runtime(TOO_LONG))
        },
    );
}

/// Copy `table`, dropping `false` from lists so that
/// `{ "git", work and "awscli" }` works, and rejecting what would otherwise
/// be lost or misread without a word.
fn clean(
    lua: &Lua,
    table: &Table,
    at: &str,
    depth: usize,
    hooks: &mut Vec<Function>,
) -> anyhow::Result<(Table, Yaml)> {
    let here = if at.is_empty() { "the config" } else { at };
    let lua_err = |e: mlua::Error| anyhow::anyhow!("{here}: {}", message(&e));
    anyhow::ensure!(
        depth < MAX_DEPTH,
        "{here} is nested too deeply; does a table contain itself?"
    );

    let mut items: Vec<(i64, Value)> = Vec::new();
    let mut fields: Vec<(String, Value)> = Vec::new();
    for pair in table.pairs::<Value, Value>() {
        match pair.map_err(lua_err)? {
            (Value::Integer(i), v) => items.push((i, v)),
            (Value::String(k), v) => fields.push((k.to_string_lossy(), v)),
            (k, _) => anyhow::bail!("{here} has a {} as a key", k.type_name()),
        }
    }
    anyhow::ensure!(
        items.is_empty() || fields.is_empty(),
        "{here} mixes list items with named fields ('{}')",
        fields.first().map_or("", |(k, _)| k)
    );

    let out = lua.create_table().map_err(lua_err)?;
    if !items.is_empty() {
        items.sort_by_key(|(i, _)| *i);
        // Lua's own length stops at a gap, silently dropping what follows.
        anyhow::ensure!(
            items.iter().zip(1..).all(|((i, _), n)| *i == n),
            "{here} has a nil inside the list. For an optional item, write \
             `condition and \"name\"`, which gives false; heimdal skips those"
        );
        let mut raw = Vec::new();
        for (i, v) in items {
            if matches!(v, Value::Boolean(false)) {
                continue;
            }
            let (v, r) = clean_value(lua, v, &format!("{at}[{i}]"), depth, hooks)?;
            out.push(v).map_err(lua_err)?;
            raw.push(r);
        }
        return Ok((out, Yaml::Sequence(raw)));
    }

    let mut raw = serde_yaml_ng::Mapping::new();
    for (k, v) in fields {
        let path = if at.is_empty() {
            k.clone()
        } else {
            format!("{at}.{k}")
        };
        let (v, r) = clean_value(lua, v, &path, depth, hooks)?;
        // `{}` could be a list or a table. The config's types settle that,
        // except in list items such as hooks, which come in several shapes.
        // There, only these two fields are tables.
        // (Not `t.is_empty()`: in mlua 0.10 that can overrun Lua's stack.)
        let empty = match &r {
            Yaml::Mapping(m) => m.is_empty(),
            Yaml::Sequence(s) => s.is_empty(),
            _ => false,
        };
        if let Value::Table(t) = &v {
            if empty && at.contains('[') && !["when", "vars"].contains(&k.as_str()) {
                t.set_metatable(Some(lua.array_metatable()));
            }
        }
        out.set(k.as_str(), v).map_err(lua_err)?;
        raw.insert(Yaml::from(k), r);
    }
    Ok((out, Yaml::Mapping(raw)))
}

fn clean_value(
    lua: &Lua,
    v: Value,
    at: &str,
    depth: usize,
    hooks: &mut Vec<Function>,
) -> anyhow::Result<(Value, Yaml)> {
    Ok(match v {
        Value::Table(t) => {
            let (t, raw) = clean(lua, &t, at, depth + 1, hooks)?;
            (Value::Table(t), raw)
        }
        // Stands in for the function in the config; see `HookEntry::Function`.
        Value::Function(f) if is_hook(at) => {
            let info = f.info();
            let defined = format!(
                "{}:{}",
                info.short_src.unwrap_or_default(),
                info.line_defined.unwrap_or_default()
            );
            let stand_in = || -> mlua::Result<(Value, Yaml)> {
                let t = lua.create_table()?;
                t.set("lua_hook", hooks.len())?;
                t.set("at", defined)?;
                let raw = lua.from_value(Value::Table(t.clone()))?;
                Ok((Value::Table(t), raw))
            };
            let result = stand_in().map_err(|e| anyhow::anyhow!("{at}: {}", message(&e)))?;
            hooks.push(f);
            result
        }
        Value::Function(_) => {
            anyhow::bail!("{at} is a function. Did you forget to call it, as in `name()`?")
        }
        v => {
            let raw = lua
                .from_value(v.clone())
                .map_err(|e| anyhow::anyhow!("{at}: {}", message(&e)))?;
            (v, raw)
        }
    })
}

/// Every name written in the Lua source `text`, outside comments: the words in
/// its strings and code, such as `awscli` in `if work then add("awscli") end`.
///
/// This is how package removal tells a package that a condition left out on
/// this machine, which is still written in the file, from one the user deleted.
pub fn names_in(text: &str) -> HashSet<String> {
    // Characters that appear in package names and ids of any manager.
    let in_name = |c: char| c.is_alphanumeric() || "-_.@/+:".contains(c);
    without_comments(text)
        .split(|c| !in_name(c))
        .filter(|w| !w.is_empty())
        .map(String::from)
        .collect()
}

/// `text` with each comment replaced by a space.
fn without_comments(text: &str) -> String {
    /// The length of `[[`, `[=[`, ... at the start of `s`, if there is one.
    fn long_open(s: &str) -> Option<usize> {
        let level = s
            .strip_prefix('[')?
            .bytes()
            .take_while(|b| *b == b'=')
            .count();
        s[1 + level..].starts_with('[').then_some(level + 2)
    }
    /// Where the long bracket at the start of `s` ends.
    fn long_end(s: &str, open: usize) -> usize {
        let close = format!("]{}]", "=".repeat(open - 2));
        s[open..]
            .find(&close)
            .map_or(s.len(), |i| open + i + close.len())
    }

    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let len = if let Some(comment) = rest.strip_prefix("--") {
            out.push(' ');
            let end = match long_open(comment) {
                Some(open) => long_end(comment, open),
                None => comment.find('\n').unwrap_or(comment.len()),
            };
            rest = &comment[end..];
            continue;
        } else if let Some(open) = long_open(rest) {
            long_end(rest, open)
        } else if c == '"' || c == '\'' {
            let mut escaped = false;
            rest[1..]
                .find(|x| {
                    let ends = !escaped && (x == c || x == '\n');
                    escaped = !escaped && x == '\\';
                    ends
                })
                .map_or(rest.len(), |i| i + 2)
        } else {
            c.len_utf8()
        };
        out.push_str(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

/// `text` as a Lua string literal.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c if c.is_ascii_control() => out.push_str(&format!("\\{:03}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `at` is an entry in a list of hooks, e.g.
/// `profiles.work.hooks.post_apply[1]`.
fn is_hook(at: &str) -> bool {
    let list = at.strip_suffix(']').and_then(|s| s.rsplit_once('['));
    let Some((list, _)) = list else { return false };
    ["pre_apply", "post_apply", "pre_sync", "post_sync"]
        .iter()
        .any(|phase| {
            list.strip_suffix(phase)
                .is_some_and(|s| s == "hooks." || s.ends_with(".hooks."))
        })
}

/// The part of a Lua error that helps the user, without the stack traceback.
pub(crate) fn message(e: &mlua::Error) -> String {
    let text = match e {
        mlua::Error::CallbackError { cause, .. } => return message(cause),
        mlua::Error::RuntimeError(m) => m.clone(),
        mlua::Error::SyntaxError { message, .. } => message.clone(),
        mlua::Error::DeserializeError(m) => m.clone(),
        mlua::Error::MemoryError(_) => "the config used too much memory".to_string(),
        other => other.to_string(),
    };
    text.split("\nstack traceback:")
        .next()
        .unwrap_or_default()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{resolve_profile, HookEntry};

    fn run(text: &str) -> anyhow::Result<HeimdalConfig> {
        load(text, Path::new("/nonexistent/heimdal.lua")).map(|(c, _, _)| c)
    }

    fn err(text: &str) -> String {
        run(text).unwrap_err().to_string()
    }

    /// A config whose `work` profile has `body`.
    fn with(body: &str) -> String {
        format!("return {{ heimdal = {{ version = '1' }}, profiles = {{ work = {{ {body} }} }} }}")
    }

    #[test]
    fn computes_the_same_config_as_yaml() {
        let lua = r#"
            local tools = { "git" }
            for _, t in ipairs({ "go", "rust" }) do table.insert(tools, t) end
            return {
              heimdal = { version = "1" },
              prune = "auto",
              packages = { common = { "zsh", { default = "docker", apt = "docker-ce" } } },
              profiles = {
                base = {},
                work = {
                  extends = "base",
                  dotfiles = { ".vimrc", { source = "a", target = "~/a", when = { os = { "linux" } } }, { source = "b", target = "~/b", when = { os = {} } } },
                  packages = { homebrew = tools, mas = { { id = 42, name = "Slack" } } },
                  hooks = { post_apply = { "echo hi", { command = "x", os = {}, fail_on_error = false } } },
                  templates = { { src = "t", dest = "~/t", vars = { name = "me" } } },
                },
              },
            }"#;
        let yaml = r#"
heimdal: { version: "1" }
prune: auto
packages: { common: [zsh, { default: docker, apt: docker-ce }] }
profiles:
  base: {}
  work:
    extends: base
    dotfiles: [.vimrc, { source: a, target: ~/a, when: { os: [linux] } }, { source: b, target: ~/b, when: { os: [] } }]
    packages: { homebrew: [git, go, rust], mas: [{ id: 42, name: Slack }] }
    hooks: { post_apply: ["echo hi", { command: x, os: [], fail_on_error: false }] }
    templates: [{ src: t, dest: ~/t, vars: { name: me } }]
"#;
        let from_yaml: HeimdalConfig = serde_yaml_ng::from_str(yaml).unwrap();
        assert_eq!(
            serde_yaml_ng::to_value(run(lua).unwrap()).unwrap(),
            serde_yaml_ng::to_value(from_yaml).unwrap()
        );
    }

    #[test]
    fn knows_the_machine() {
        let c = run(&with(
            "packages = { apt = { heimdal.os, heimdal.hostname } }",
        ))
        .unwrap();
        assert_eq!(
            c.profiles["work"].packages.apt,
            [crate::utils::os_name(), &crate::utils::hostname()]
        );
    }

    #[test]
    fn false_in_a_list_is_skipped() {
        let c = run(&with(
            "packages = { apt = { 'a', false and 'b', 'c' } }, hooks = { pre_apply = { false } }",
        ))
        .unwrap();
        let p = resolve_profile(&c, "work").unwrap();
        assert_eq!(p.packages.apt, ["a", "c"]);
        assert!(p.hooks.pre_apply.is_empty());
        // But not in a named field, where it means something.
        let c = run(&with(
            "hooks = { pre_apply = { { command = 'x', fail_on_error = false } } }",
        ))
        .unwrap();
        assert!(matches!(
            &c.profiles["work"].hooks.pre_apply[0],
            HookEntry::Full {
                fail_on_error: false,
                ..
            }
        ));
    }

    #[test]
    fn silent_mistakes_are_errors() {
        let e = err(&with("packages = { apt = { 'a', nil, 'c' } }"));
        assert!(e.contains("profiles.work.packages.apt has a nil"), "{e}");
        let e = err(&with("packages = { apt = { 'a', x = 1 } }"));
        assert!(e.contains("mixes list items"), "{e}");
        let e = err(&with("dotfiles = heimdal.glob"));
        assert!(e.contains("profiles.work.dotfiles is a function"), "{e}");
        let e = err("local t = {}; t.t = t; return t");
        assert!(e.contains("contain itself"), "{e}");
    }

    /// Lua keeps the values in use on a stack that grows in steps. Being off
    /// by one there only shows at certain sizes, so go through all of them.
    #[test]
    fn loads_configs_of_any_size() {
        for n in 0..200 {
            let list = "'x', ".repeat(n);
            let c = run(&with(&format!(
                "ignore = {{ {list} }}, dotfiles = {{ {{ source = 'a', target = 'b', when = {{ os = {{ {list} }} }} }} }}"
            )))
            .unwrap();
            assert_eq!(c.profiles["work"].ignore.len(), n);
        }
    }

    #[test]
    fn errors_say_where() {
        assert!(err("return {\n  a = \n}").starts_with("heimdal.lua:3:"));
        assert!(err("local x\nreturn x.y").starts_with("heimdal.lua:2:"));
        assert!(err("heimdal = 1").contains("must end with `return"));
        let e = err(&with("packages = { apt = 'git' }"));
        assert!(
            e.starts_with("heimdal.lua: profiles.work.packages.apt:"),
            "{e}"
        );
        for e in [err("error('no')"), err("return heimdal.glob('/etc/*')")] {
            assert!(!e.contains("traceback"), "{e}");
        }
    }

    #[test]
    fn loading_cannot_touch_the_system() {
        for name in [
            "os",
            "io",
            "package",
            "require",
            "dofile",
            "loadfile",
            "load",
            "debug",
            "coroutine",
        ] {
            assert!(
                run(&format!("assert({name} == nil); {}", with(""))).is_ok(),
                "{name} is available"
            );
        }
    }

    #[test]
    fn runaway_configs_are_stopped() {
        assert!(err("while true do end").contains("endless loop"));
        // pcall can't be used to outlast the limit.
        assert!(run("while true do pcall(function() while true do end end) end").is_err());
        assert!(run("return ('x'):rep(1e9)").is_err());
    }

    #[test]
    fn glob_lists_the_repo_only() {
        let dir = tempfile::tempdir().unwrap();
        for f in [".config/b/x", ".config/a", ".git/config", "heimdal.lua"] {
            let p = dir.path().join(f);
            crate::utils::ensure_parent_exists(&p).unwrap();
            std::fs::write(p, "").unwrap();
        }
        let file = dir.path().join("heimdal.lua");
        let get = |body: &str| {
            let (c, _, _) = load(&with(body), &file).unwrap();
            let entries = &c.profiles["work"].dotfiles;
            entries
                .iter()
                .map(|e| e.source().to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            get("dotfiles = heimdal.glob('.config/*')"),
            [".config/a", ".config/b"]
        );
        assert_eq!(get("dotfiles = heimdal.glob('*')"), [".config"]);
        assert!(load(&with("dotfiles = heimdal.glob('../*')"), &file).is_err());
        assert_eq!(
            get("dotfiles = { heimdal.exists('.config/a') and 'yes', heimdal.exists('no') and 'no' }"),
            ["yes"]
        );
    }

    #[test]
    fn names_ignore_comments_but_not_strings() {
        let names = names_in(
            r#"
            local a = "awscli" -- "commented"
            --[[ "block" ]] add('owner/tap/ketch') --[==[ "deep" ]] "still" ]==]
            local b = [[ long1
              -- long2 ]]
            local c = "a \" -- quoted" .. 'python@3.14'
            mas = { { id = 803453959 } }
            local dashes = "--not-a-comment"
            "#,
        );
        for present in [
            "awscli",
            "owner/tap/ketch",
            "long1",
            "long2",
            "quoted",
            "python@3.14",
            "803453959",
            "--not-a-comment",
        ] {
            assert!(names.contains(present), "{present} missing: {names:?}");
        }
        for absent in ["commented", "block", "deep", "still"] {
            assert!(!names.contains(absent), "{absent} found");
        }
        // Unfinished or odd input must not panic.
        for odd in ["\"abc", "--[[", "[==", "'\\", "é--ü", "--"] {
            names_in(odd);
        }
    }

    #[test]
    fn quote_round_trips() {
        let lua = Lua::new();
        for text in ["plain", "a \"b\" \\ c", "new\nline\r", "\u{1}2", "ünïcode"] {
            let back: String = lua.load(format!("return {}", quote(text))).eval().unwrap();
            assert_eq!(back, text);
        }
    }
}
