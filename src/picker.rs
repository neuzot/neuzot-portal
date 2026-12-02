use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};
use crossterm::style::{Color, Print, ResetColor, SetAttribute, SetForegroundColor, Attribute};
use crossterm::terminal::{
    self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::execute;

use crate::backend::PickerMode;

#[derive(Debug, Clone)]
pub struct PickerCliArgs {
    pub mode: PickerMode,
    pub start_dir: PathBuf,
    pub out_file: PathBuf,
    pub multiple: bool,
    pub title: String,
    pub default_name: String,
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    path: PathBuf,
    is_dir: bool,
}

struct PickerState {
    args: PickerCliArgs,
    cwd: PathBuf,
    entries: Vec<Entry>,
    filtered: Vec<usize>,
    cursor: usize,
    scroll: usize,
    query: String,
    save_name: String,
    editing_save_name: bool,
    show_hidden: bool,
    marked: BTreeSet<PathBuf>,
}

impl PickerState {
    fn new(args: PickerCliArgs) -> Self {
        let cwd = if args.start_dir.is_dir() {
            args.start_dir.clone()
        } else {
            PathBuf::from("/")
        };
        let save_name = args.default_name.clone();
        let editing_save_name = args.mode == PickerMode::Save;
        let mut st = Self {
            args,
            cwd,
            entries: Vec::new(),
            filtered: Vec::new(),
            cursor: 0,
            scroll: 0,
            query: String::new(),
            save_name,
            editing_save_name,
            show_hidden: false,
            marked: BTreeSet::new(),
        };
        st.reload_entries();
        st
    }

    fn reload_entries(&mut self) {
        self.entries.clear();
        if let Some(parent) = self.cwd.parent() {
            self.entries.push(Entry {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
            });
        }

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.cwd) {
            for item in rd.flatten() {
                let name = item.file_name().to_string_lossy().into_owned();
                if !self.show_hidden && name.starts_with('.') {
                    continue;
                }
                let path = item.path();
                let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
                if self.args.mode == PickerMode::Directory && !is_dir {
                    continue;
                }
                let entry = Entry { name, path, is_dir };
                if is_dir {
                    dirs.push(entry);
                } else {
                    files.push(entry);
                }
            }
        }
        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.entries.extend(dirs);
        self.entries.extend(files);
        self.refilter();
    }

    fn refilter(&mut self) {
        let q = self.query.to_lowercase();
        self.filtered = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                if q.is_empty() {
                    return true;
                }
                fuzzy_contains(&e.name.to_lowercase(), &q)
            })
            .map(|(i, _)| i)
            .collect();
        self.cursor = 0;
        self.scroll = 0;
    }

    fn selected_entry(&self) -> Option<&Entry> {
        self.filtered.get(self.cursor).and_then(|&i| self.entries.get(i))
    }

    fn enter_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.cwd = dir;
            self.query.clear();
            self.reload_entries();
        }
    }
}

fn fuzzy_contains(haystack: &str, needle: &str) -> bool {
    if haystack.contains(needle) {
        return true;
    }
    let mut chars = needle.chars();
    let mut current = match chars.next() {
        Some(c) => c,
        None => return true,
    };
    for h in haystack.chars() {
        if h == current {
            match chars.next() {
                Some(next) => current = next,
                None => return true,
            }
        }
    }
    false
}

pub fn run_picker(args: PickerCliArgs) -> io::Result<bool> {
    let mut state = PickerState::new(args);
    let mut stdout = io::stdout();
    terminal::enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen, Hide)?;

    let outcome = run_loop(&mut stdout, &mut state);

    execute!(stdout, Show, LeaveAlternateScreen)?;
    terminal::disable_raw_mode()?;

    match outcome? {
        Some(paths) => {
            let mut body = String::new();
            for p in &paths {
                body.push_str(&p.to_string_lossy());
                body.push('\n');
            }
            fs::write(&state.args.out_file, body)?;
            Ok(true)
        }
        None => Ok(false),
    }
}

fn run_loop(stdout: &mut io::Stdout, st: &mut PickerState) -> io::Result<Option<Vec<PathBuf>>> {
    loop {
        render(stdout, st)?;
        if let Event::Key(key) = event::read()? {
            if let Some(done) = handle_key(st, key) {
                return Ok(done);
            }
        }
    }
}

/// Returns `Some(Some(paths))` to confirm, `Some(None)` to cancel, `None` to continue.
fn handle_key(st: &mut PickerState, key: KeyEvent) -> Option<Option<Vec<PathBuf>>> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

    match key.code {
        KeyCode::Esc => return Some(None),
        KeyCode::Char('c') if ctrl => return Some(None),
        KeyCode::Char('.') if ctrl => {
            st.show_hidden = !st.show_hidden;
            st.reload_entries();
            return None;
        }
        KeyCode::Tab if st.args.mode == PickerMode::Save => {
            st.editing_save_name = !st.editing_save_name;
            return None;
        }
        KeyCode::Char('s') if ctrl => {
            return match st.args.mode {
                PickerMode::Directory => Some(Some(vec![st.cwd.clone()])),
                PickerMode::Save => {
                    let name = st.save_name.trim();
                    if name.is_empty() {
                        None
                    } else {
                        Some(Some(vec![st.cwd.join(name)]))
                    }
                }
                PickerMode::Open => {
                    if !st.marked.is_empty() {
                        Some(Some(st.marked.iter().cloned().collect()))
                    } else if let Some(e) = st.selected_entry()
                        && !e.is_dir
                    {
                        Some(Some(vec![e.path.clone()]))
                    } else {
                        None
                    }
                }
            };
        }
        _ => {}
    }

    // Save-filename input mode
    if st.editing_save_name {
        match key.code {
            KeyCode::Enter => {
                let name = st.save_name.trim();
                if !name.is_empty() {
                    return Some(Some(vec![st.cwd.join(name)]));
                }
            }
            KeyCode::Backspace => {
                st.save_name.pop();
            }
            KeyCode::Up | KeyCode::Down => {
                st.editing_save_name = false;
            }
            KeyCode::Char(c) if !ctrl => {
                st.save_name.push(c);
            }
            _ => {}
        }
        return None;
    }

    // List navigation & filter mode
    match key.code {
        KeyCode::Up => {
            st.cursor = st.cursor.saturating_sub(1);
        }
        KeyCode::Char('k') if ctrl => {
            st.cursor = st.cursor.saturating_sub(1);
        }
        KeyCode::Down => {
            if st.cursor + 1 < st.filtered.len() {
                st.cursor += 1;
            }
        }
        KeyCode::Char('j') if ctrl => {
            if st.cursor + 1 < st.filtered.len() {
                st.cursor += 1;
            }
        }
        KeyCode::Left => {
            if let Some(parent) = st.cwd.parent() {
                st.enter_dir(parent.to_path_buf());
            }
        }
        KeyCode::Char('h') if ctrl => {
            if let Some(parent) = st.cwd.parent() {
                st.enter_dir(parent.to_path_buf());
            }
        }
        KeyCode::Char(' ') | KeyCode::Tab if st.args.multiple => {
            if let Some(entry) = st.selected_entry().cloned()
                && !entry.is_dir
            {
                if !st.marked.remove(&entry.path) {
                    st.marked.insert(entry.path);
                }
                if st.cursor + 1 < st.filtered.len() {
                    st.cursor += 1;
                }
            }
        }
        KeyCode::Enter => {
            if let Some(entry) = st.selected_entry().cloned() {
                if entry.is_dir {
                    st.enter_dir(entry.path);
                } else {
                    match st.args.mode {
                        PickerMode::Open => {
                            if !st.marked.is_empty() {
                                return Some(Some(st.marked.iter().cloned().collect()));
                            }
                            return Some(Some(vec![entry.path]));
                        }
                        PickerMode::Save => {
                            st.save_name = entry.name;
                            st.editing_save_name = true;
                        }
                        PickerMode::Directory => {}
                    }
                }
            } else if st.args.mode == PickerMode::Directory {
                return Some(Some(vec![st.cwd.clone()]));
            }
        }
        KeyCode::Backspace => {
            if st.query.pop().is_some() {
                st.refilter();
            } else if let Some(parent) = st.cwd.parent() {
                st.enter_dir(parent.to_path_buf());
            }
        }
        KeyCode::Char(c) if !ctrl => {
            st.query.push(c);
            st.refilter();
        }
        _ => {}
    }
    None
}

fn render(stdout: &mut io::Stdout, st: &mut PickerState) -> io::Result<()> {
    let (cols, rows) = terminal::size().unwrap_or((80, 24));
    let cols = cols as usize;
    let rows = rows as usize;
    let header_lines = 3usize;
    let footer_lines = if st.args.mode == PickerMode::Save { 3 } else { 2 };
    let list_height = rows.saturating_sub(header_lines + footer_lines).max(1);

    if st.cursor < st.scroll {
        st.scroll = st.cursor;
    } else if st.cursor >= st.scroll + list_height {
        st.scroll = st.cursor + 1 - list_height;
    }

    let ice = Color::Rgb { r: 120, g: 190, b: 255 };
    let muted = Color::Rgb { r: 130, g: 145, b: 165 };
    let accent = Color::Rgb { r: 170, g: 225, b: 255 };

    execute!(stdout, MoveTo(0, 0), Clear(ClearType::All))?;

    // Header
    let mode_tag = match st.args.mode {
        PickerMode::Open => if st.args.multiple { "OPEN MULTIPLE" } else { "OPEN FILE" },
        PickerMode::Save => "SAVE FILE",
        PickerMode::Directory => "SELECT DIR",
    };
    let title = if st.args.title.is_empty() {
        "Neuzot 0S Picker"
    } else {
        &st.args.title
    };
    execute!(
        stdout,
        SetForegroundColor(ice),
        SetAttribute(Attribute::Bold),
        Print(truncate(&format!("  [{mode_tag}] {title}"), cols)),
        SetAttribute(Attribute::Reset),
        MoveTo(0, 1),
        SetForegroundColor(muted),
        Print(truncate(&format!("  {}", st.cwd.display()), cols)),
        MoveTo(0, 2),
        SetForegroundColor(accent),
        Print(truncate(&format!("  Filter > {}", st.query), cols)),
        ResetColor
    )?;

    // File list
    for row in 0..list_height {
        let idx = st.scroll + row;
        let y = (header_lines + row) as u16;
        execute!(stdout, MoveTo(0, y))?;
        let Some(&entry_idx) = st.filtered.get(idx) else {
            continue;
        };
        let entry = &st.entries[entry_idx];
        let is_cur = idx == st.cursor && !st.editing_save_name;
        let is_marked = st.marked.contains(&entry.path);
        let mark_str = if is_marked { "*" } else { " " };
        let prefix = if is_cur { ">" } else { " " };
        let icon = if entry.is_dir { "/" } else { "" };
        let line = format!(" {prefix}{mark_str} {}{icon}", entry.name);

        if is_cur {
            execute!(
                stdout,
                SetForegroundColor(ice),
                SetAttribute(Attribute::Bold),
                Print(truncate(&line, cols)),
                SetAttribute(Attribute::Reset),
                ResetColor
            )?;
        } else if entry.is_dir {
            execute!(
                stdout,
                SetForegroundColor(accent),
                Print(truncate(&line, cols)),
                ResetColor
            )?;
        } else {
            execute!(stdout, Print(truncate(&line, cols)))?;
        }
    }

    // Footer
    let footer_y = (rows.saturating_sub(footer_lines)) as u16;
    if st.args.mode == PickerMode::Save {
        let focus_hint = if st.editing_save_name { "[TYPING]" } else { "[Tab to edit]" };
        execute!(
            stdout,
            MoveTo(0, footer_y),
            SetForegroundColor(if st.editing_save_name { ice } else { muted }),
            Print(truncate(&format!("  Save as {focus_hint}: {}_", st.save_name), cols)),
            ResetColor
        )?;
    }

    let help = match st.args.mode {
        PickerMode::Open if st.args.multiple => {
            "  Enter: open/confirm | Space: mark | Ctrl+S: confirm marked | Ctrl+.: hidden | Esc: cancel"
        }
        PickerMode::Open => {
            "  Enter: open/select | Left/BS: up | Ctrl+.: hidden | Esc: cancel"
        }
        PickerMode::Save => {
            "  Tab: toggle list/filename | Enter/Ctrl+S: save | Ctrl+.: hidden | Esc: cancel"
        }
        PickerMode::Directory => {
            "  Enter: enter dir | Ctrl+S: select current dir | Ctrl+.: hidden | Esc: cancel"
        }
    };
    let help_y = (rows.saturating_sub(1)) as u16;
    execute!(
        stdout,
        MoveTo(0, help_y),
        SetForegroundColor(muted),
        Print(truncate(help, cols)),
        ResetColor
    )?;
    stdout.flush()
}

fn truncate(s: &str, max_cols: usize) -> String {
    if max_cols == 0 {
        return String::new();
    }
    s.chars().take(max_cols).collect()
}

pub fn parse_picker_args(args: &[String]) -> Result<PickerCliArgs, String> {
    let mut mode = PickerMode::Open;
    let mut start_dir = PathBuf::from(".");
    let mut out_file: Option<PathBuf> = None;
    let mut multiple = false;
    let mut title = String::new();
    let mut default_name = String::new();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mode" => {
                i += 1;
                let v = args.get(i).ok_or("--mode requires a value")?;
                mode = PickerMode::parse(v).ok_or_else(|| format!("invalid mode: {v}"))?;
            }
            "--start-dir" => {
                i += 1;
                start_dir = PathBuf::from(args.get(i).ok_or("--start-dir requires a value")?);
            }
            "--out" => {
                i += 1;
                out_file = Some(PathBuf::from(args.get(i).ok_or("--out requires a value")?));
            }
            "--multiple" => multiple = true,
            "--title" => {
                i += 1;
                title = args.get(i).ok_or("--title requires a value")?.clone();
            }
            "--default-name" => {
                i += 1;
                default_name = args.get(i).ok_or("--default-name requires a value")?.clone();
            }
            other => return Err(format!("unknown picker arg: {other}")),
        }
        i += 1;
    }

    let out_file = out_file.ok_or("--out is required")?;
    Ok(PickerCliArgs {
        mode,
        start_dir,
        out_file,
        multiple,
        title,
        default_name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_match_handles_subsequence() {
        assert!(fuzzy_contains("2026-12-02-roadmap.md", "road"));
        assert!(fuzzy_contains("2026-12-02-roadmap.md", "26rm"));
        assert!(!fuzzy_contains("alpha.txt", "xyz"));
    }

    #[test]
    fn parses_cli_flags() {
        let raw: Vec<String> = vec![
            "--mode", "save",
            "--start-dir", "/tmp",
            "--out", "/tmp/out.txt",
            "--default-name", "hello.rs",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let parsed = parse_picker_args(&raw).unwrap();
        assert_eq!(parsed.mode, PickerMode::Save);
        assert_eq!(parsed.start_dir, PathBuf::from("/tmp"));
        assert_eq!(parsed.default_name, "hello.rs");
    }
}
