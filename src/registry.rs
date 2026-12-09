use flate2::read::GzDecoder;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::OnceLock;

const COMMANDS_GZ: &[u8] = include_bytes!("../assets/commands.json.gz");
const HAND_WRITTEN_GZ: &[u8] = include_bytes!("../assets/hand-written-commands.json.gz");
const SCHEMAS_GZ: &[u8] = include_bytes!("../assets/schemas.json.gz");

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandsFile {
    pub version: String,
    pub commands: Vec<CommandMeta>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommandMeta {
    pub command: String,
    pub name: String,
    pub full_path: Vec<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub usage: Option<String>,
    #[serde(default)]
    pub arguments: Vec<ArgMeta>,
    #[serde(default)]
    pub options: Vec<OptionMeta>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub has_request_body: bool,
    #[serde(default)]
    pub http_method: Option<String>,
    #[serde(default)]
    pub api_path: Option<String>,
    #[serde(default)]
    pub operation_id: Option<String>,
    #[serde(default)]
    pub hide_command: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArgMeta {
    pub name: String,
    #[serde(default)]
    pub position: usize,
    #[serde(rename = "type", default)]
    pub arg_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionMeta {
    pub name: String,
    #[serde(default)]
    pub alias: Option<String>,
    #[serde(rename = "type", default)]
    pub opt_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub default: Option<Value>,
    #[serde(rename = "enum", default)]
    pub enum_values: Option<Vec<Value>>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemasFile {
    pub version: String,
    pub schemas: BTreeMap<String, SchemaEntry>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaEntry {
    pub operation_id: String,
    pub http_method: String,
    pub path: String,
    #[serde(default)]
    pub path_params: Vec<SchemaParam>,
    #[serde(default)]
    pub query_params: Vec<SchemaParam>,
    #[serde(default)]
    pub has_request_body: bool,
    #[serde(default)]
    pub request_body_fields: Vec<SchemaParam>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaParam {
    pub name: String,
    #[serde(rename = "type", default)]
    pub param_type: String,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

pub struct Registry {
    pub generated: Vec<CommandMeta>,
    pub hand_written: Vec<CommandMeta>,
    by_path: HashMap<Vec<String>, usize>,
}

static REGISTRY: OnceLock<Registry> = OnceLock::new();
static SCHEMAS: OnceLock<SchemasFile> = OnceLock::new();

fn gunzip(bytes: &[u8]) -> String {
    let mut decoder = GzDecoder::new(bytes);
    let mut s = String::new();
    decoder
        .read_to_string(&mut s)
        .expect("embedded gzip metadata must be valid");
    s
}

pub fn registry() -> &'static Registry {
    REGISTRY.get_or_init(|| {
        let gen_file: CommandsFile =
            serde_json::from_str(&gunzip(COMMANDS_GZ)).expect("valid commands.json");
        let hw_file: CommandsFile =
            serde_json::from_str(&gunzip(HAND_WRITTEN_GZ)).expect("valid hand-written-commands.json");

        let mut by_path = HashMap::with_capacity(gen_file.commands.len());
        for (idx, cmd) in gen_file.commands.iter().enumerate() {
            by_path.insert(cmd.full_path.clone(), idx);
        }

        Registry {
            generated: gen_file.commands,
            hand_written: hw_file.commands,
            by_path,
        }
    })
}

pub fn schemas() -> &'static SchemasFile {
    SCHEMAS.get_or_init(|| {
        serde_json::from_str(&gunzip(SCHEMAS_GZ)).expect("valid schemas.json")
    })
}

impl Registry {
    pub fn find_generated(&self, path: &[String]) -> Option<&CommandMeta> {
        self.by_path.get(path).map(|&idx| &self.generated[idx])
    }

    pub fn all_commands(&self) -> impl Iterator<Item = &CommandMeta> {
        self.hand_written.iter().chain(self.generated.iter())
    }

    /// Find the longest matching command path prefix from positional tokens.
    /// Returns `(matched_command, remaining_positional_args)`.
    pub fn resolve_generated<'a>(
        &'a self,
        positionals: &[String],
    ) -> Option<(&'a CommandMeta, Vec<String>)> {
        let max_len = positionals.len().min(6);
        for len in (1..=max_len).rev() {
            let prefix = &positionals[..len];
            if let Some(cmd) = self.find_generated(prefix) {
                return Some((cmd, positionals[len..].to_vec()));
            }
        }
        None
    }

    /// List direct children (subgroups or leaf commands) under `prefix`.
    pub fn children_of(&self, prefix: &[String]) -> BTreeMap<String, String> {
        let mut children: BTreeMap<String, String> = BTreeMap::new();
        for cmd in self.all_commands() {
            if cmd.hide_command {
                continue;
            }
            if cmd.full_path.len() > prefix.len() && cmd.full_path[..prefix.len()] == *prefix {
                let next = &cmd.full_path[prefix.len()];
                if cmd.full_path.len() == prefix.len() + 1 {
                    let desc = cmd
                        .summary
                        .as_deref()
                        .filter(|s| !s.is_empty())
                        .unwrap_or(&cmd.description);
                    children.insert(next.clone(), first_line(desc));
                } else {
                    children
                        .entry(next.clone())
                        .or_insert_with(|| format!("Operations for {next}"));
                }
            }
        }
        children
    }

    /// Format top-level or subgroup help text.
    pub fn format_group_help(&self, prefix: &[String]) -> String {
        let mut out = String::new();
        if prefix.is_empty() {
            out.push_str("cf <command> [options]\n\n");
            out.push_str("The Cloudflare CLI (Rust) - manage your Cloudflare resources\n\n");
        } else {
            out.push_str(&format!("cf {} <command> [options]\n\n", prefix.join(" ")));
        }

        let children = self.children_of(prefix);
        if !children.is_empty() {
            out.push_str("Commands\n");
            let max_name = children
                .keys()
                .map(|k| k.len())
                .max()
                .unwrap_or(10)
                .clamp(10, 32);
            let cmd_prefix = if prefix.is_empty() {
                "cf".to_string()
            } else {
                format!("cf {}", prefix.join(" "))
            };
            for (name, desc) in &children {
                let full = format!("{cmd_prefix} {name}");
                let width = cmd_prefix.len() + 1 + max_name;
                out.push_str(&format!("  {full:<width$}  {}\n", truncate(desc, 72)));
            }
            out.push('\n');
        }

        out.push_str("Global flags\n");
        out.push_str("  -q, --quiet          Suppress non-essential output                  [boolean]\n");
        out.push_str("  -z, --zone           Zone ID or domain name (CLOUDFLARE_ZONE_ID)    [string]\n");
        out.push_str("      --account-id     Account ID (CLOUDFLARE_ACCOUNT_ID)             [string]\n");
        out.push_str("      --profile        Use a specific auth profile                    [string]\n");
        out.push_str("  -m, --mode           Mode used to evaluate project configuration    [string]\n");
        out.push_str("  -h, --help           Show help                                      [boolean]\n");
        out.push_str("  -v, --version        Show version number                            [boolean]\n");
        out.push_str("\nFor more information, visit https://developers.cloudflare.com/\n");
        out
    }

    /// Format help text for a specific leaf command.
    pub fn format_command_help(&self, cmd: &CommandMeta) -> String {
        let mut out = String::new();
        let usage = cmd
            .usage
            .as_deref()
            .unwrap_or(&cmd.command);
        out.push_str(&format!("{usage}\n\n"));

        if let Some(summary) = &cmd.summary {
            if !summary.is_empty() {
                out.push_str(&format!("{summary}\n\n"));
            }
        }
        if !cmd.description.is_empty() {
            out.push_str(&format!("{}\n\n", cmd.description));
        }
        if let (Some(method), Some(path)) = (&cmd.http_method, &cmd.api_path) {
            out.push_str(&format!("Endpoint: {method} {path}\n\n"));
        }

        if !cmd.arguments.is_empty() {
            out.push_str("Arguments\n");
            for arg in &cmd.arguments {
                let req = if arg.required { " [required]" } else { "" };
                out.push_str(&format!(
                    "  {:<24} {} ({}){req}\n",
                    arg.name,
                    first_line(&arg.description),
                    arg.arg_type
                ));
            }
            out.push('\n');
        }

        if !cmd.options.is_empty() {
            out.push_str("Options\n");
            for opt in &cmd.options {
                let flag = if let Some(alias) = &opt.alias {
                    format!("-{alias}, --{}", opt.name)
                } else {
                    format!("    --{}", opt.name)
                };
                let mut tags = vec![opt.opt_type.clone()];
                if opt.required {
                    tags.push("required".to_string());
                }
                if let Some(vals) = &opt.enum_values {
                    let s: Vec<String> = vals
                        .iter()
                        .map(|v| v.as_str().map(str::to_string).unwrap_or_else(|| v.to_string()))
                        .collect();
                    tags.push(format!("choices: {}", s.join(", ")));
                }
                out.push_str(&format!(
                    "  {:<28} {} [{}]\n",
                    flag,
                    first_line(&opt.description),
                    tags.join(", ")
                ));
            }
            out.push('\n');
        }

        out.push_str("Global flags\n");
        out.push_str("  -q, --quiet          Suppress non-essential output\n");
        out.push_str("  -z, --zone           Zone ID or domain name\n");
        out.push_str("      --account-id     Account ID\n");
        out.push_str("      --profile        Auth profile name\n");
        out.push_str("  -h, --help           Show help\n");
        out
    }

    /// Search commands by keyword query (scored by path, summary, description).
    pub fn search(&self, query: &str, limit: usize) -> Vec<SearchResult> {
        let terms: Vec<String> = query
            .to_lowercase()
            .split_whitespace()
            .map(str::to_string)
            .collect();
        if terms.is_empty() {
            return Vec::new();
        }

        let mut scored: Vec<(i32, &CommandMeta)> = Vec::new();
        for cmd in self.all_commands() {
            if cmd.hide_command {
                continue;
            }
            let path_lower = cmd.command.to_lowercase();
            let summary_lower = cmd.summary.as_deref().unwrap_or("").to_lowercase();
            let desc_lower = cmd.description.to_lowercase();

            let mut score = 0i32;
            let mut matched_terms = 0usize;

            for term in &terms {
                let mut term_score = 0i32;
                if cmd.full_path.iter().any(|seg| seg.eq_ignore_ascii_case(term)) {
                    term_score += 50;
                } else if path_lower.contains(term) {
                    term_score += 30;
                }
                if summary_lower.contains(term) {
                    term_score += 20;
                }
                if desc_lower.contains(term) {
                    term_score += 5;
                }
                if term_score > 0 {
                    matched_terms += 1;
                    score += term_score;
                }
            }

            if matched_terms == terms.len() {
                score += 40;
            }
            if score > 0 {
                scored.push((score, cmd));
            }
        }

        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.command.cmp(&b.1.command)));
        scored
            .into_iter()
            .take(limit)
            .map(|(score, cmd)| SearchResult {
                command: cmd.command.clone(),
                summary: cmd
                    .summary
                    .clone()
                    .unwrap_or_else(|| first_line(&cmd.description)),
                http_method: cmd.http_method.clone(),
                api_path: cmd.api_path.clone(),
                score,
            })
            .collect()
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub command: String,
    pub summary: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_method: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_path: Option<String>,
    pub score: i32,
}

fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").trim().to_string()
}

fn truncate(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let taken: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{taken}…")
    } else {
        taken
    }
}
