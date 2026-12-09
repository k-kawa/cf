use crate::parser::ParsedArgs;
use crate::registry::registry;
use anyhow::{bail, Result};

pub fn handle(sub: &[String], parsed: &ParsedArgs) -> Result<()> {
    if parsed.global.help || sub.is_empty() {
        println!(
            "cf complete <shell>

Generate shell completion scripts for bash, zsh, or fish.

Examples:
  cf complete bash >> ~/.bashrc
  cf complete zsh >> ~/.zshrc
  cf complete fish > ~/.config/fish/completions/cf.fish"
        );
        return Ok(());
    }

    match sub[0].as_str() {
        "bash" => print!("{BASH_COMPLETION}"),
        "zsh" => print!("{ZSH_COMPLETION}"),
        "fish" => print!("{FISH_COMPLETION}"),
        other => bail!("Unsupported shell '{other}'. Supported shells: bash, zsh, fish"),
    }
    Ok(())
}

/// Internal dynamic completion helper called by shell completion scripts: `cf __complete <words...>`
pub fn handle_dynamic_complete(words: &[String]) {
    let reg = registry();
    let (prefix, current) = match words.split_last() {
        Some((last, rest)) => (rest.to_vec(), last.as_str()),
        None => (Vec::new(), ""),
    };

    if current.starts_with('-') {
        if let Some((cmd, _)) = reg.resolve_generated(&prefix) {
            for opt in &cmd.options {
                let flag = format!("--{}", opt.name);
                if flag.starts_with(current) {
                    println!("{flag}");
                }
            }
        }
        for gf in ["--quiet", "--zone", "--account-id", "--profile", "--help", "--version"] {
            if gf.starts_with(current) {
                println!("{gf}");
            }
        }
        return;
    }

    let children = reg.children_of(&prefix);
    for name in children.keys() {
        if name.starts_with(current) {
            println!("{name}");
        }
    }
}

const BASH_COMPLETION: &str = r#"_cf_completions() {
    local words=("${COMP_WORDS[@]:1}")
    local candidates
    candidates=$(cf __complete "${words[@]}" 2>/dev/null)
    COMPREPLY=( $(compgen -W "$candidates" -- "${COMP_WORDS[COMP_CWORD]}") )
}
complete -F _cf_completions cf
complete -F _cf_completions cloudflare
"#;

const ZSH_COMPLETION: &str = r#"#compdef cf cloudflare
_cf() {
    local -a words_slice candidates
    words_slice=(${words[2,-1]})
    candidates=(${(f)"$(cf __complete "${words_slice[@]}" 2>/dev/null)"})
    compadd -a candidates
}
compdef _cf cf cloudflare
"#;

const FISH_COMPLETION: &str = r#"function __cf_complete
    set -l tokens (commandline -opc)
    set -l current (commandline -ct)
    set -e tokens[1]
    cf __complete $tokens $current 2>/dev/null
end
complete -c cf -f -a '(__cf_complete)'
complete -c cloudflare -f -a '(__cf_complete)'
"#;
