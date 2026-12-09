use anyhow::{Context, Result};
use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Strip TypeScript type syntax from source code so it can execute directly as ES Module JavaScript
/// in Cloudflare Workers (workerd) without Node.js or esbuild.
pub fn strip_typescript(source: &str) -> String {
    let mut s = source.replace("\r\n", "\n");

    // 1. Remove `import type ...;` and `export type ...;` statements
    let re_import_type = Regex::new(r"(?m)^\s*import\s+type\s+[^;\n]+;?\s*$").unwrap();
    s = re_import_type.replace_all(&s, "").into_owned();

    let re_export_type = Regex::new(r"(?m)^\s*export\s+type\s+\{[^}]*\}\s*(?:from\s+[^;\n]+)?;?\s*$").unwrap();
    s = re_export_type.replace_all(&s, "").into_owned();

    // 2. Remove `interface Name { ... }` and `export interface Name { ... }` blocks (balanced braces)
    s = remove_brace_blocks(&s, &["export interface ", "interface "]);

    // 3. Remove `type Alias = ...;` single-line or simple multi-line type aliases
    let re_type_alias = Regex::new(r"(?m)^\s*(?:export\s+)?type\s+[A-Za-z_$][A-Za-z0-9_$]*(?:<[^>]*>)?\s*=\s*[^;]+;\s*$").unwrap();
    s = re_type_alias.replace_all(&s, "").into_owned();

    // 4. Remove `satisfies Type`
    let re_satisfies = Regex::new(r"\s+satisfies\s+[A-Za-z_$][A-Za-z0-9_$.<>|\s\[\]]*").unwrap();
    s = re_satisfies.replace_all(&s, "").into_owned();

    // 5. Remove `as const` and `as Type` expressions (conservative: identifier/generic types)
    let re_as_const = Regex::new(r"\s+as\s+const\b").unwrap();
    s = re_as_const.replace_all(&s, "").into_owned();
    let re_as_type = Regex::new(r"\s+as\s+[A-Z][A-Za-z0-9_$.<>|\[\]]*").unwrap();
    s = re_as_type.replace_all(&s, "").into_owned();

    // 6. Strip function/method parameter & return type annotations:
    //    `(req: Request, env: Env): Promise<Response> {` -> `(req, env) {`
    s = strip_function_signatures(&s);

    // 7. Strip variable declaration type annotations:
    //    `const foo: string = "bar"` -> `const foo = "bar"`
    let re_var_type = Regex::new(
        r"(?m)(\b(?:const|let|var)\s+[A-Za-z_$][A-Za-z0-9_$]*)\s*:\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*(?:\s*[|&]\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*)*(\s*=)",
    )
    .unwrap();
    s = re_var_type.replace_all(&s, "$1$2").into_owned();

    // 8. Clean up excessive blank lines
    let re_blanks = Regex::new(r"\n{3,}").unwrap();
    re_blanks.replace_all(&s, "\n\n").trim().to_string() + "\n"
}

fn remove_brace_blocks(input: &str, prefixes: &[&str]) -> String {
    let mut out = String::with_capacity(input.len());
    let lines: Vec<&str> = input.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let trimmed = lines[i].trim_start();
        if prefixes.iter().any(|p| trimmed.starts_with(p)) {
            let mut depth = 0i32;
            let mut saw_open = false;
            while i < lines.len() {
                for ch in lines[i].chars() {
                    if ch == '{' {
                        depth += 1;
                        saw_open = true;
                    } else if ch == '}' {
                        depth -= 1;
                    }
                }
                i += 1;
                if saw_open && depth <= 0 {
                    break;
                }
            }
            continue;
        }
        out.push_str(lines[i]);
        out.push('\n');
        i += 1;
    }
    out
}

fn strip_function_signatures(input: &str) -> String {
    // Strip return type annotations right before `{` or `=>`, preserving whitespace before `{`/`=>`:
    // `): Promise<Response> {` -> `) {`
    let re_ret = Regex::new(
        r"\)\s*:\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*(?:\s*[|&]\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*)*(\s*(?:\{|=>))",
    )
    .unwrap();
    let step1 = re_ret.replace_all(input, ")$1").into_owned();

    // Strip parameter type annotations inside `(...)` for function/method/arrow declarations
    let re_param = Regex::new(
        r"([(,]\s*(?:\.\.\.)?[A-Za-z_$][A-Za-z0-9_$]*)\??\s*:\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*(?:\s*[|&]\s*[A-Za-z_$][A-Za-z0-9_$.<>|\[\]?&]*)*(\s*[,)=])",
    )
    .unwrap();
    let mut current = step1;
    for _ in 0..4 {
        let next = re_param.replace_all(&current, "$1$2").into_owned();
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// Bundle an entry TS/JS file and its relative local imports (`./...`, `../...`) into a single
/// ES Module string suitable for Cloudflare Workers upload.
pub fn bundle_esm(entry_path: &Path) -> Result<String> {
    let mut visited = HashSet::new();
    let mut chunks = Vec::new();
    collect_module(entry_path, &mut visited, &mut chunks, true)?;
    Ok(chunks.join("\n"))
}

fn collect_module(
    path: &Path,
    visited: &mut HashSet<PathBuf>,
    chunks: &mut Vec<String>,
    is_entry: bool,
) -> Result<()> {
    let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if !visited.insert(canon.clone()) {
        return Ok(());
    }

    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read module {}", path.display()))?;
    let is_ts = matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("ts" | "mts" | "tsx")
    );
    let stripped = if is_ts {
        strip_typescript(&raw)
    } else {
        raw
    };

    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let re_rel_import = Regex::new(
        r#"(?m)^\s*import\s+[^;\n]*?\s+from\s+["'](\.\.?/[^"']+)["'];?\s*$"#,
    )
    .unwrap();

    let mut rel_deps = Vec::new();
    for cap in re_rel_import.captures_iter(&stripped) {
        if let Some(m) = cap.get(1) {
            if let Some(resolved) = resolve_relative_module(parent, m.as_str()) {
                rel_deps.push(resolved);
            }
        }
    }

    for dep in rel_deps {
        collect_module(&dep, visited, chunks, false)?;
    }

    let mut body = re_rel_import.replace_all(&stripped, "").into_owned();
    if !is_entry {
        // Strip `export ` prefix from inlined helper modules so their declarations stay in scope
        let re_export_decl = Regex::new(r"(?m)^(\s*)export\s+(?=(?:async\s+)?(?:function|const|let|var|class)\b)").unwrap();
        body = re_export_decl.replace_all(&body, "$1").into_owned();
    }

    chunks.push(body.trim().to_string());
    Ok(())
}

fn resolve_relative_module(base: &Path, spec: &str) -> Option<PathBuf> {
    let direct = base.join(spec);
    if direct.is_file() {
        return Some(direct);
    }
    for ext in ["ts", "mts", "js", "mjs"] {
        let with_ext = base.join(format!("{spec}.{ext}"));
        if with_ext.is_file() {
            return Some(with_ext);
        }
        let idx = base.join(spec).join(format!("index.{ext}"));
        if idx.is_file() {
            return Some(idx);
        }
    }
    None
}
