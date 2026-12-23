use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::PCWSTR;

#[derive(Clone, Deserialize, Serialize)]
pub struct Config {
    pub hotkey: Hotkey,
    pub screens: Screens,
    pub filter: Filter,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Hotkey {
    pub modifiers: Vec<String>,
    pub key: String,
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Screens {
    pub screen_a: String,
    pub screen_b: String,
    pub swap_all_matching: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(from = "FilterFile")]
pub struct Filter {
    pub rules: Vec<Rule>,
}

#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct FilterFile {
    rules: Option<Vec<Rule>>,
    title_regex: String,
    exclude_regex: String,
}

impl From<FilterFile> for Filter {
    fn from(file: FilterFile) -> Self {
        let rules = file.rules.unwrap_or_else(|| {
            [
                (RuleKind::Exclude, file.exclude_regex),
                (RuleKind::Include, file.title_regex),
            ]
            .into_iter()
            .filter(|(_, pattern)| !pattern.is_empty())
            .map(|(kind, pattern)| Rule { kind, pattern })
            .collect()
        });
        Self { rules }
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Rule {
    pub kind: RuleKind,
    pub pattern: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleKind {
    Include,
    Exclude,
    ExcludeProcess,
}

impl RuleKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Include => "包括标题",
            Self::Exclude => "排除标题",
            Self::ExcludeProcess => "排除进程",
        }
    }
}

impl Rule {
    pub fn compile(&self) -> Result<Regex> {
        if self.kind == RuleKind::ExcludeProcess {
            let name = self.pattern.trim();
            if name.is_empty() || name.contains(['/', '\\', ':', '*', '?']) {
                bail!("请输入进程文件名，例如 chrome.exe");
            }
            let suffix = if name.to_ascii_lowercase().ends_with(".exe") {
                ""
            } else {
                r"\.exe"
            };
            return Ok(Regex::new(&format!(
                r"(?i)\A{}{suffix}\z",
                regex::escape(name)
            ))?);
        }
        if self.pattern.is_empty() {
            bail!("正则表达式不能为空。");
        }
        Ok(Regex::new(&self.pattern)?)
    }
}

pub struct Rules {
    ordered: Vec<(RuleKind, Regex)>,
    unmatched_allowed: bool,
}

impl Rules {
    #[cfg(test)]
    fn matches(&self, title: &str) -> bool {
        self.matches_window(title, || None)
    }

    pub fn matches_window(&self, title: &str, process: impl FnOnce() -> Option<String>) -> bool {
        let process = std::cell::LazyCell::new(process);
        self.ordered
            .iter()
            .find(|(kind, regex)| match kind {
                RuleKind::ExcludeProcess => {
                    process.as_deref().is_some_and(|name| regex.is_match(name))
                }
                _ => regex.is_match(title),
            })
            .map_or(self.unmatched_allowed, |(kind, _)| {
                *kind == RuleKind::Include
            })
    }
}

impl Config {
    pub fn defaults() -> Self {
        serde_json::from_str(include_str!("../config.json")).expect("valid bundled defaults")
    }

    pub fn validate(&self) -> Result<Rules> {
        if self.screens.screen_a.is_empty()
            || self.screens.screen_b.is_empty()
            || self
                .screens
                .screen_a
                .eq_ignore_ascii_case(&self.screens.screen_b)
        {
            bail!("请选择两块不同的屏幕。");
        }
        self.hotkey.codes()?;
        let ordered = self
            .filter
            .rules
            .iter()
            .enumerate()
            .map(|(index, rule)| {
                let regex = rule
                    .compile()
                    .with_context(|| format!("第 {} 条{}规则无效", index + 1, rule.kind.label()))?;
                Ok((rule.kind, regex))
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Rules {
            unmatched_allowed: !ordered.iter().any(|(kind, _)| *kind == RuleKind::Include),
            ordered,
        })
    }
}

impl Hotkey {
    pub fn codes(&self) -> Result<(HOT_KEY_MODIFIERS, u32)> {
        let mut modifiers = MOD_NOREPEAT;
        for name in &self.modifiers {
            let flag = match name.to_ascii_lowercase().as_str() {
                "alt" => MOD_ALT,
                "ctrl" => MOD_CONTROL,
                "shift" => MOD_SHIFT,
                "win" => MOD_WIN,
                _ => bail!("未知快捷键修饰键 {name}"),
            };
            modifiers |= flag;
        }
        if modifiers == MOD_NOREPEAT {
            bail!("快捷键至少需要一个修饰键。");
        }
        let upper = self.key.to_ascii_uppercase();
        let code = (1..=254)
            .find(|&code| key_name(code).is_some_and(|name| name.eq_ignore_ascii_case(&upper)))
            .with_context(|| format!("不支持的快捷键 {}", self.key))?;
        Ok((modifiers, code))
    }

    pub fn label(&self) -> String {
        self.modifiers
            .iter()
            .chain(std::iter::once(&self.key))
            .cloned()
            .collect::<Vec<_>>()
            .join(" + ")
    }
}

pub fn key_name(code: u32) -> Option<String> {
    match code {
        0x30..=0x39 | 0x41..=0x5a => char::from_u32(code).map(|c| c.to_string()),
        0x70..=0x87 if code != 0x7b => Some(format!("F{}", code - 0x6f)),
        0x21 => Some("PageUp".into()),
        0x22 => Some("PageDown".into()),
        0x23 => Some("End".into()),
        0x24 => Some("Home".into()),
        0x25 => Some("Left".into()),
        0x26 => Some("Up".into()),
        0x27 => Some("Right".into()),
        0x28 => Some("Down".into()),
        0x20 => Some("Space".into()),
        0x2d => Some("Insert".into()),
        0x2e => Some("Delete".into()),
        _ => None,
    }
}

pub fn path() -> Result<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").context("找不到 LOCALAPPDATA")?;
    Ok(PathBuf::from(base).join("WinSwapper").join("config.json"))
}

pub fn load(path: &Path) -> Result<Config> {
    let bytes = fs::read(path).with_context(|| format!("无法读取 {}", path.display()))?;
    serde_json::from_slice(&bytes).with_context(|| format!("配置 JSON 无效：{}", path.display()))
}

pub fn save(path: &Path, config: &Config) -> Result<()> {
    fs::create_dir_all(path.parent().context("配置目录无效")?)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut bytes = serde_json::to_vec_pretty(config)?;
    bytes.push(b'\n');
    let result = fs::write(&temp, bytes).and_then(|()| fs::rename(&temp, path));
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result.context("无法保存配置")
}

pub fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn message(
    owner: windows::Win32::Foundation::HWND,
    message: &str,
    flags: windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_STYLE,
) -> windows::Win32::UI::WindowsAndMessaging::MESSAGEBOX_RESULT {
    use windows::Win32::UI::WindowsAndMessaging::MessageBoxW;
    let message = wide(message);
    let title = wide("WindowSwapper");
    unsafe {
        MessageBoxW(
            owner,
            PCWSTR(message.as_ptr()),
            PCWSTR(title.as_ptr()),
            flags,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_exclusions_are_literal_lazy_and_ordered() {
        let mut cfg = Config::defaults();
        cfg.filter = serde_json::from_str(
            r#"{"rules":[
            {"kind":"include","pattern":"Keep"},
            {"kind":"exclude_process","pattern":"a.b"},
            {"kind":"exclude_process","pattern":"Editor.EXE"},
            {"kind":"include","pattern":"Work"}
        ]}"#,
        )
        .unwrap();
        let r = cfg.validate().unwrap();
        assert!(r.matches_window("Keep", || panic!()));
        assert!(!r.matches_window("Work", || Some("A.B.exe".into())));
        assert!(!r.matches_window("Work", || Some("editor.exe".into())));
        assert!(r.matches_window("Work", || Some("axb.exe".into())));
        assert!(r.matches_window("Work", || None));
    }

    #[test]
    fn legacy_filter_keeps_exclusion_priority_and_serializes_as_a_list() {
        let mut cfg = Config::defaults();
        cfg.filter = serde_json::from_str(
            r#"{"title_regex":"Editor","exclude_regex":"Private","skip_fullscreen":true}"#,
        )
        .unwrap();
        let rules = cfg.validate().unwrap();
        assert!(rules.matches("Editor"));
        assert!(!rules.matches("Private Editor"));
        assert!(!rules.matches("Browser"));
        let saved = serde_json::to_value(&cfg.filter).unwrap();
        assert_eq!(saved["rules"][0]["kind"], "exclude");
        assert_eq!(saved["rules"][1]["kind"], "include");
        assert!(saved.get("exclude_regex").is_none());
    }

    #[test]
    fn the_first_matching_rule_wins_and_include_rules_deny_unmatched_titles() {
        let mut cfg = Config::defaults();
        cfg.filter = serde_json::from_str(
            r#"{"rules":[
            {"kind":"include","pattern":"Editor"},
            {"kind":"exclude","pattern":"Private"},
            {"kind":"include","pattern":"Browser"}
        ]}"#,
        )
        .unwrap();
        let rules = cfg.validate().unwrap();
        assert!(rules.matches("Private Editor"));
        assert!(!rules.matches("Private Browser"));
        assert!(rules.matches("Browser"));
        assert!(!rules.matches("Mail"));

        cfg.filter.rules.swap(0, 1);
        assert!(!cfg.validate().unwrap().matches("Private Editor"));
        cfg.filter.rules.truncate(1);
        assert!(cfg.validate().unwrap().matches("Mail"));
        cfg.filter.rules[0].pattern = "[".into();
        assert!(cfg.validate().is_err());
        cfg.filter.rules.clear();
        assert!(cfg.validate().unwrap().matches("Mail"));
    }
}
