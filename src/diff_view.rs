use std::collections::HashSet;

use eframe::egui;

use crate::app::{SPACE_SM, SPACE_XS};
use crate::claude::{parse_hunk_header, parse_hunk_header_counts};
use crate::settings::SemanticColors;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DiffViewMode {
    Inline,
    SideBySide,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedDiff {
    pub files: Vec<FileDiff>,
}

#[derive(Debug, Clone)]
pub(crate) struct FileDiff {
    pub old_path: String,
    pub new_path: String,
    pub hunks: Vec<DiffHunk>,
}

impl FileDiff {
    /// Path to display in the file header. For deleted files (`new_path` is
    /// `/dev/null`) fall back to the previous name so the user can see which
    /// file was removed instead of an opaque `/dev/null`.
    pub fn display_path(&self) -> &str {
        if self.new_path == "/dev/null" && !self.old_path.is_empty() {
            &self.old_path
        } else {
            &self.new_path
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DiffHunk {
    /// The verbatim `@@ ... @@` header line. Stable key for re-finding this
    /// hunk in a re-read diff (via `git::match_hunk_header`) — positional
    /// indices are not stable across parses because this parser skips files
    /// without textual hunks (binary, mode-only, pure renames).
    pub header: String,
    pub new_start: usize,
    pub lines: Vec<DiffLine>,
    pub sbs_pairs: Vec<(Option<usize>, Option<usize>)>,
}

#[derive(Debug, Clone)]
pub(crate) struct DiffLine {
    pub kind: DiffLineKind,
    pub old_lineno: Option<usize>,
    pub new_lineno: Option<usize>,
    pub content: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DiffLineKind {
    Context,
    Addition,
    Deletion,
}

/// Maximum number of bytes of a single diff line we hand to egui for layout.
///
/// egui lays out each line as one unwrapped galley, and text-layout cost grows
/// with the line length. A single very long line (minified JS, a lockfile, an
/// embedded data URI, …) can make `epaint::text::layout` spin for tens of
/// seconds and hang the whole UI. Capping the displayed text keeps per-frame
/// layout bounded regardless of how pathological the diff is.
const MAX_DISPLAY_LINE_BYTES: usize = 2000;

/// Maximum number of diff lines we lay out in a single render pass.
///
/// [`MAX_DISPLAY_LINE_BYTES`] bounds the cost of any *single* line, but a diff
/// with a huge *number* of lines (a regenerated lockfile, a vendored bundle, a
/// mass reformat) is just as fatal: the diff view has no row virtualization, so
/// every line becomes a galley every frame. Hundreds of thousands of galleys
/// balloon epaint's galley cache to tens of GB and make a single frame take
/// long enough that a background thread's `ctx.request_repaint()` read-lock
/// exceeds epaint's 10s deadlock detector. That panic is raised inside the
/// objc/winit `extern "C"` callback that drives the frame, where it cannot
/// unwind, so the process aborts ("panic in a function that cannot unwind").
/// Capping the rendered line count keeps each frame bounded; the remainder is
/// hidden behind a notice.
const MAX_RENDERED_DIFF_LINES: usize = 20_000;

/// Return a display-safe version of a diff line, truncated on a char boundary
/// if it exceeds [`MAX_DISPLAY_LINE_BYTES`]. Short lines are borrowed unchanged.
fn display_line(content: &str) -> std::borrow::Cow<'_, str> {
    if content.len() <= MAX_DISPLAY_LINE_BYTES {
        return std::borrow::Cow::Borrowed(content);
    }
    let mut end = MAX_DISPLAY_LINE_BYTES;
    while end > 0 && !content.is_char_boundary(end) {
        end -= 1;
    }
    std::borrow::Cow::Owned(format!(
        "{}… [line truncated, {} chars]",
        &content[..end],
        content.chars().count()
    ))
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

pub(crate) fn parse_unified_diff(diff_text: &str) -> ParsedDiff {
    let mut files = Vec::new();
    let lines: Vec<&str> = diff_text.lines().collect();
    let mut i = 0;

    while i < lines.len() {
        let is_file_header =
            lines[i].starts_with("--- ") && i + 1 < lines.len() && lines[i + 1].starts_with("+++ ");
        if !is_file_header {
            i += 1;
            continue;
        }

        let old_path = lines[i]
            .strip_prefix("--- a/")
            .or_else(|| lines[i].strip_prefix("--- "))
            .unwrap_or("")
            .to_string();
        let new_path = lines[i + 1]
            .strip_prefix("+++ b/")
            .or_else(|| lines[i + 1].strip_prefix("+++ "))
            .unwrap_or("")
            .to_string();
        i += 2;

        let (hunks, next_i) = parse_file_hunks(&lines, i);
        i = next_i;
        files.push(FileDiff {
            old_path,
            new_path,
            hunks,
        });
    }

    ParsedDiff { files }
}

/// Parse all hunks for a single file, starting at position `i`.
/// Returns the hunks and the updated line index.
fn parse_file_hunks(lines: &[&str], mut i: usize) -> (Vec<DiffHunk>, usize) {
    let mut hunks = Vec::new();

    while i < lines.len() && !lines[i].starts_with("--- ") {
        if !lines[i].starts_with("@@ ") {
            i += 1;
            continue;
        }

        let (old_start, new_start, _) = parse_hunk_header(lines[i]);
        let (old_count, new_count) = parse_hunk_header_counts(lines[i]);
        let header = lines[i].to_string();
        i += 1;

        let (hunk_lines, next_i) =
            parse_hunk_lines(lines, i, (old_start, old_count), (new_start, new_count));
        i = next_i;

        let sbs_pairs = build_sbs_pair_indices(&hunk_lines);
        hunks.push(DiffHunk {
            header,
            new_start,
            lines: hunk_lines,
            sbs_pairs,
        });
    }

    (hunks, i)
}

/// Parse the individual lines within a single hunk.
/// Returns the diff lines and the updated line index.
///
/// The `(start, count)` pairs come from the `@@` header. The counts decide
/// where the hunk ends: a deleted line whose content begins with `-- ` renders
/// as `--- ...` and must stay hunk content, not terminate the hunk as a file
/// header. While budget for a line's side remains it is consumed as content;
/// once both budgets are spent (or a line no longer fits them) the hunk is done.
fn parse_hunk_lines(
    lines: &[&str],
    mut i: usize,
    (mut old_line, mut old_left): (usize, usize),
    (mut new_line, mut new_left): (usize, usize),
) -> (Vec<DiffLine>, usize) {
    let mut hunk_lines = Vec::new();

    while i < lines.len() && (old_left > 0 || new_left > 0) {
        let line = lines[i];
        if line.starts_with('\\') {
            // "\ No newline at end of file" — marker, not a content line.
            i += 1;
            continue;
        }
        let fits_budget = match line.as_bytes().first() {
            Some(b'+') => new_left > 0,
            Some(b'-') => old_left > 0,
            Some(b' ') | None => old_left > 0 && new_left > 0,
            _ => false,
        };
        if !fits_budget {
            break;
        }
        let Some(diff_line) = classify_hunk_line(line, &mut old_line, &mut new_line) else {
            break;
        };
        match diff_line.kind {
            DiffLineKind::Addition => new_left -= 1,
            DiffLineKind::Deletion => old_left -= 1,
            DiffLineKind::Context => {
                old_left -= 1;
                new_left -= 1;
            }
        }
        hunk_lines.push(diff_line);
        i += 1;
    }

    (hunk_lines, i)
}

/// Classify a single line within a hunk, updating line counters.
/// Returns `None` if the line doesn't match any expected prefix.
fn classify_hunk_line(line: &str, old_line: &mut usize, new_line: &mut usize) -> Option<DiffLine> {
    if let Some(content) = line.strip_prefix('+') {
        let dl = DiffLine {
            kind: DiffLineKind::Addition,
            old_lineno: None,
            new_lineno: Some(*new_line),
            content: content.to_string(),
        };
        *new_line += 1;
        Some(dl)
    } else if let Some(content) = line.strip_prefix('-') {
        let dl = DiffLine {
            kind: DiffLineKind::Deletion,
            old_lineno: Some(*old_line),
            new_lineno: None,
            content: content.to_string(),
        };
        *old_line += 1;
        Some(dl)
    } else if line.starts_with(' ') || line.is_empty() {
        let content = if line.is_empty() { "" } else { &line[1..] };
        let dl = DiffLine {
            kind: DiffLineKind::Context,
            old_lineno: Some(*old_line),
            new_lineno: Some(*new_line),
            content: content.to_string(),
        };
        *old_line += 1;
        *new_line += 1;
        Some(dl)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Shared rendering helpers
// ---------------------------------------------------------------------------

/// Optional search highlight state for diff rendering.
pub(crate) struct DiffSearchHighlight<'a> {
    pub query_lower: &'a str,
    /// The current match to scroll to: (file_idx, hunk_idx, line_idx).
    pub current: Option<(usize, usize, usize)>,
}

/// Return the line number of the first non-context change in the file (new side).
fn first_change_line(file: &FileDiff) -> usize {
    for hunk in &file.hunks {
        for line in &hunk.lines {
            if line.kind != DiffLineKind::Context {
                if let Some(n) = line.new_lineno {
                    return n;
                }
                return hunk.new_start;
            }
        }
    }
    file.hunks.first().map(|h| h.new_start).unwrap_or(1)
}

/// Count additions and deletions in a file.
fn count_file_changes(file: &FileDiff) -> (usize, usize) {
    file.hunks
        .iter()
        .flat_map(|h| &h.lines)
        .fold((0, 0), |(add, del), l| match l.kind {
            DiffLineKind::Addition => (add + 1, del),
            DiffLineKind::Deletion => (add, del + 1),
            _ => (add, del),
        })
}

/// Render the collapsible file header.
/// Returns `(collapse_toggled, open_clicked)`.
fn render_file_header(
    ui: &mut egui::Ui,
    file: &FileDiff,
    is_collapsed: bool,
    colors: &SemanticColors,
) -> (bool, bool) {
    let arrow = if is_collapsed { "\u{25B6}" } else { "\u{25BC}" };
    let (additions, deletions) = count_file_changes(file);
    let stats = format!(" +{} -{}", additions, deletions);

    let mut toggled = false;
    let mut open = false;

    ui.horizontal(|ui| {
        if ui
            .add(
                egui::Label::new(
                    egui::RichText::new(format!("{} {}{}", arrow, file.display_path(), stats))
                        .strong()
                        .color(colors.diff_header()),
                )
                .sense(egui::Sense::click()),
            )
            .clicked()
        {
            toggled = true;
        }
        if file.new_path != "/dev/null"
            && ui
                .small_button("\u{2197}")
                .on_hover_text("Open file at first change")
                .clicked()
        {
            open = true;
        }
    });

    (toggled, open)
}

/// Toggle file collapsed state.
fn toggle_collapsed(collapsed_files: &mut HashSet<usize>, file_idx: usize) {
    if collapsed_files.contains(&file_idx) {
        collapsed_files.remove(&file_idx);
    } else {
        collapsed_files.insert(file_idx);
    }
}

/// Iterate over files, rendering collapsible headers and calling `render_hunks`
/// for each expanded file. Shared by inline and side-by-side modes.
/// Returns `Some((path, line))` if the user clicked the open button on a file.
///
/// `render_hunks` receives a shared line budget and must return `true` when it
/// stopped early because the budget ran out (see [`MAX_RENDERED_DIFF_LINES`]).
fn render_diff_files(
    ui: &mut egui::Ui,
    diff: &ParsedDiff,
    collapsed_files: &mut HashSet<usize>,
    colors: &SemanticColors,
    mut render_hunks: impl FnMut(&mut egui::Ui, &FileDiff, usize, &mut usize) -> bool,
) -> Option<(String, usize)> {
    let mut open_request = None;
    let mut budget = MAX_RENDERED_DIFF_LINES;
    let mut truncated = false;

    for (file_idx, file) in diff.files.iter().enumerate() {
        let is_collapsed = collapsed_files.contains(&file_idx);
        let (toggled, open) = render_file_header(ui, file, is_collapsed, colors);
        if toggled {
            toggle_collapsed(collapsed_files, file_idx);
        }
        if open {
            open_request = Some((file.new_path.clone(), first_change_line(file)));
        }

        if collapsed_files.contains(&file_idx) {
            ui.separator();
            continue;
        }

        ui.add_space(SPACE_XS);
        let hit_limit = render_hunks(ui, file, file_idx, &mut budget);
        ui.separator();
        if hit_limit {
            truncated = true;
            break;
        }
    }

    if truncated {
        ui.add_space(SPACE_SM);
        ui.label(
            egui::RichText::new(format!(
                "\u{26A0} Diff too large to display fully \u{2014} showing the first {} lines to keep the UI responsive.",
                MAX_RENDERED_DIFF_LINES
            ))
            .italics()
            .color(colors.secondary_text),
        );
    }

    open_request
}

/// Compute effective background for a diff line considering search state.
fn effective_background(
    is_current: bool,
    is_match: bool,
    default_bg: Option<egui::Color32>,
    colors: &SemanticColors,
) -> Option<egui::Color32> {
    if is_current {
        Some(colors.search_current_bg())
    } else if is_match {
        Some(colors.search_match_bg())
    } else {
        default_bg
    }
}

// ---------------------------------------------------------------------------
// Inline diff rendering
// ---------------------------------------------------------------------------

/// Colors used by both inline and side-by-side diff rendering.
struct DiffColors {
    green_bg: egui::Color32,
    red_bg: egui::Color32,
    green_text: egui::Color32,
    red_text: egui::Color32,
    context_text: egui::Color32,
    gutter_color: egui::Color32,
}

impl DiffColors {
    fn from_semantic(colors: &SemanticColors) -> Self {
        Self {
            green_bg: colors.addition_bg(),
            red_bg: colors.deletion_bg(),
            green_text: colors.addition_text(),
            red_text: colors.deletion_text(),
            context_text: colors.secondary_text,
            gutter_color: colors.tertiary_text,
        }
    }
}

/// Shared context for rendering a diff row, bundling position, search,
/// and color state so individual render functions need fewer parameters.
struct DiffRowContext<'a> {
    file_idx: usize,
    hunk_idx: usize,
    current_match: Option<(usize, usize, usize)>,
    query_lower: &'a str,
    colors: &'a SemanticColors,
    dc: &'a DiffColors,
    /// Height of one rendered inline row, learned from the first row that is
    /// laid out. Rows outside the visible clip rect then only reserve this
    /// height instead of laying out their labels (see [`row_is_offscreen`]).
    row_height: &'a std::cell::Cell<Option<f32>>,
}

/// Whether the next row would be entirely outside the visible part of the
/// scroll area (with one row of margin), so it can be skipped. Returns the
/// row height to reserve in that case.
pub(crate) fn row_is_offscreen(ui: &egui::Ui, row_height: Option<f32>) -> Option<f32> {
    let height = row_height?;
    let top = ui.next_widget_position().y;
    let clip = ui.clip_rect();
    (top + height < clip.top() - height || top > clip.bottom() + height).then_some(height)
}

/// Determine prefix, text color, and background color for a diff line kind.
fn line_style(
    kind: DiffLineKind,
    dc: &DiffColors,
) -> (&'static str, egui::Color32, Option<egui::Color32>) {
    match kind {
        DiffLineKind::Addition => ("+", dc.green_text, Some(dc.green_bg)),
        DiffLineKind::Deletion => ("-", dc.red_text, Some(dc.red_bg)),
        DiffLineKind::Context => (" ", dc.context_text, None),
    }
}

pub(crate) fn render_inline_diff(
    ui: &mut egui::Ui,
    diff: &ParsedDiff,
    collapsed_files: &mut HashSet<usize>,
    search: Option<&DiffSearchHighlight<'_>>,
    colors: &SemanticColors,
) -> Option<(String, usize)> {
    render_diff_files(
        ui,
        diff,
        collapsed_files,
        colors,
        |ui, file, file_idx, budget| {
            render_inline_file_hunks(ui, file, file_idx, search, colors, budget)
        },
    )
}

/// Render all hunks for a single file in inline mode, consuming from the shared
/// line `budget`. Returns `true` if it stopped before rendering every line
/// because the budget ran out.
fn render_inline_file_hunks(
    ui: &mut egui::Ui,
    file: &FileDiff,
    file_idx: usize,
    search: Option<&DiffSearchHighlight<'_>>,
    colors: &SemanticColors,
    budget: &mut usize,
) -> bool {
    let dc = DiffColors::from_semantic(colors);
    let row_height = std::cell::Cell::new(None);

    for (hunk_idx, hunk) in file.hunks.iter().enumerate() {
        let ctx = DiffRowContext {
            file_idx,
            hunk_idx,
            current_match: search.as_ref().and_then(|s| s.current),
            query_lower: search.as_ref().map(|s| s.query_lower).unwrap_or(""),
            colors,
            dc: &dc,
            row_height: &row_height,
        };
        for (line_idx, line) in hunk.lines.iter().enumerate() {
            if *budget == 0 {
                return true;
            }
            render_inline_line(ui, line, line_idx, &ctx);
            *budget -= 1;
        }
        ui.add_space(SPACE_SM);
    }
    false
}

/// Render a single inline diff line.
fn render_inline_line(
    ui: &mut egui::Ui,
    line: &DiffLine,
    line_idx: usize,
    ctx: &DiffRowContext<'_>,
) {
    let old_num = line
        .old_lineno
        .map(|n| format!("{:>4}", n))
        .unwrap_or_else(|| "    ".to_string());
    let new_num = line
        .new_lineno
        .map(|n| format!("{:>4}", n))
        .unwrap_or_else(|| "    ".to_string());
    let (prefix, text_color, bg_color) = line_style(line.kind, ctx.dc);

    let is_search =
        !ctx.query_lower.is_empty() && line.content.to_lowercase().contains(ctx.query_lower);
    let is_current = ctx.current_match == Some((ctx.file_idx, ctx.hunk_idx, line_idx));

    // Off-screen rows only reserve their height: laying out two labels per
    // line for a multi-thousand-line diff on every frame is what made
    // scrolling a review expensive. The current search match always renders
    // so `scroll_to_me` can reach it.
    if !is_current && let Some(height) = row_is_offscreen(ui, ctx.row_height.get()) {
        ui.allocate_exact_size(egui::vec2(0.0, height), egui::Sense::hover());
        return;
    }

    let display = display_line(&line.content);
    let response = ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!("{} {} {}", old_num, new_num, prefix))
                .monospace()
                .color(ctx.dc.gutter_color),
        );
        if is_search {
            render_highlighted_text(ui, &display, ctx.query_lower, text_color, ctx.colors);
        } else {
            ui.label(
                egui::RichText::new(display.as_ref())
                    .monospace()
                    .color(text_color),
            );
        }
    });

    ctx.row_height.set(Some(response.response.rect.height()));

    if is_current {
        response.response.scroll_to_me(Some(egui::Align::Center));
    }

    if let Some(bg) = effective_background(is_current, is_search, bg_color, ctx.colors) {
        ui.painter().rect_filled(response.response.rect, 0, bg);
    }
}

/// Render text with search query highlighted.
fn render_highlighted_text(
    ui: &mut egui::Ui,
    text: &str,
    query_lower: &str,
    base_color: egui::Color32,
    colors: &SemanticColors,
) {
    let highlight_bg = colors.search_highlight_bg();
    let highlight_fg = colors.accent_text();
    let text_lower = text.to_lowercase();
    let mut pos = 0;

    // Lay out segments in a single horizontal flow
    while pos < text.len() {
        if let Some(match_start) = text_lower[pos..].find(query_lower) {
            let abs_start = pos + match_start;
            let abs_end = abs_start + query_lower.len();
            // Text before match
            if abs_start > pos {
                ui.label(
                    egui::RichText::new(&text[pos..abs_start])
                        .monospace()
                        .color(base_color),
                );
            }
            // Matched text
            let resp = ui.label(
                egui::RichText::new(&text[abs_start..abs_end])
                    .monospace()
                    .color(highlight_fg)
                    .background_color(highlight_bg),
            );
            // Paint highlight background behind the label
            ui.painter().rect_filled(resp.rect, 2, highlight_bg);
            // Re-paint text on top so it's visible above the rect
            let galley = ui.painter().layout_no_wrap(
                text[abs_start..abs_end].to_string(),
                egui::FontId::monospace(ui.text_style_height(&egui::TextStyle::Monospace)),
                highlight_fg,
            );
            ui.painter().galley(resp.rect.min, galley, highlight_fg);
            pos = abs_end;
        } else {
            // Remainder
            ui.label(
                egui::RichText::new(&text[pos..])
                    .monospace()
                    .color(base_color),
            );
            break;
        }
    }
}

// ---------------------------------------------------------------------------
// Side-by-side diff rendering
// ---------------------------------------------------------------------------

pub(crate) fn render_side_by_side_diff(
    ui: &mut egui::Ui,
    diff: &ParsedDiff,
    collapsed_files: &mut HashSet<usize>,
    search: Option<&DiffSearchHighlight<'_>>,
    colors: &SemanticColors,
) -> Option<(String, usize)> {
    let dc = DiffColors::from_semantic(colors);
    let sbs_ctx = SbsFileRenderCtx {
        search,
        colors,
        dc: &dc,
        sep_color: colors.separator,
    };

    render_diff_files(
        ui,
        diff,
        collapsed_files,
        colors,
        |ui, file, file_idx, budget| render_sbs_file_hunks(ui, file, file_idx, &sbs_ctx, budget),
    )
}

struct SbsFileRenderCtx<'a> {
    search: Option<&'a DiffSearchHighlight<'a>>,
    colors: &'a SemanticColors,
    dc: &'a DiffColors,
    sep_color: egui::Color32,
}

/// Render all hunks for a single file in side-by-side mode, consuming from the
/// shared line `budget`. Returns `true` if it stopped before rendering every
/// row because the budget ran out.
fn render_sbs_file_hunks(
    ui: &mut egui::Ui,
    file: &FileDiff,
    file_idx: usize,
    sbs_ctx: &SbsFileRenderCtx<'_>,
    budget: &mut usize,
) -> bool {
    for (hunk_idx, hunk) in file.hunks.iter().enumerate() {
        if *budget == 0 {
            return true;
        }
        let mut hit_limit = false;
        // Side-by-side rows live in a Grid and are not culled (yet).
        let no_culling = std::cell::Cell::new(None);
        egui::Grid::new(format!(
            "sbs_{}_{}_{}",
            file.new_path, hunk_idx, hunk.new_start
        ))
        .num_columns(5)
        .spacing([SPACE_XS, 0.0])
        .min_col_width(0.0)
        .show(ui, |ui| {
            let ctx = DiffRowContext {
                file_idx,
                hunk_idx,
                current_match: sbs_ctx.search.as_ref().and_then(|s| s.current),
                query_lower: sbs_ctx.search.as_ref().map(|s| s.query_lower).unwrap_or(""),
                colors: sbs_ctx.colors,
                dc: sbs_ctx.dc,
                row_height: &no_culling,
            };

            for (left_idx, right_idx) in &hunk.sbs_pairs {
                if *budget == 0 {
                    hit_limit = true;
                    break;
                }
                let left = left_idx.and_then(|i| hunk.lines.get(i).map(|l| (i, l)));
                let right = right_idx.and_then(|i| hunk.lines.get(i).map(|l| (i, l)));
                render_sbs_row(ui, left, right, &ctx, sbs_ctx.sep_color);
                ui.end_row();
                *budget -= 1;
            }
        });

        ui.add_space(SPACE_SM);
        if hit_limit {
            return true;
        }
    }
    false
}

/// Check if one side of a pair is the current search match.
fn is_side_current(
    side: Option<(usize, &DiffLine)>,
    current_match: Option<(usize, usize, usize)>,
    file_idx: usize,
    hunk_idx: usize,
) -> bool {
    side.map(|(idx, _)| current_match == Some((file_idx, hunk_idx, idx)))
        .unwrap_or(false)
}

/// Render a line number gutter cell.
fn render_sbs_line_number(ui: &mut egui::Ui, lineno: Option<usize>, gutter_color: egui::Color32) {
    let text = lineno
        .map(|n| format!("{:>4}", n))
        .unwrap_or_else(|| "    ".to_string());
    ui.label(egui::RichText::new(text).monospace().color(gutter_color));
}

/// Style parameters for one side of a side-by-side content cell.
struct SbsCellStyle {
    highlight_kind: DiffLineKind,
    highlight_text: egui::Color32,
    highlight_bg: egui::Color32,
    context_text: egui::Color32,
}

/// Render a content cell on one side of the side-by-side view.
fn render_sbs_content_cell(
    ui: &mut egui::Ui,
    side: Option<(usize, &DiffLine)>,
    side_is_current: bool,
    query_lower: &str,
    style: &SbsCellStyle,
    colors: &SemanticColors,
) {
    let Some((_, line)) = side else {
        ui.label(egui::RichText::new(" ").monospace());
        return;
    };

    let (color, bg) = if line.kind == style.highlight_kind {
        (style.highlight_text, Some(style.highlight_bg))
    } else {
        (style.context_text, None)
    };
    let is_match = !query_lower.is_empty() && line.content.to_lowercase().contains(query_lower);
    let resp = ui.label(
        egui::RichText::new(display_line(&line.content))
            .monospace()
            .color(color),
    );

    if let Some(bg) = effective_background(side_is_current, is_match, bg, colors) {
        ui.painter().rect_filled(resp.rect, 0, bg);
    }
}

/// Render one complete row (left number, left content, separator, right number, right content).
fn render_sbs_row(
    ui: &mut egui::Ui,
    left: Option<(usize, &DiffLine)>,
    right: Option<(usize, &DiffLine)>,
    ctx: &DiffRowContext<'_>,
    sep_color: egui::Color32,
) {
    let left_is_current = is_side_current(left, ctx.current_match, ctx.file_idx, ctx.hunk_idx);
    let right_is_current = is_side_current(right, ctx.current_match, ctx.file_idx, ctx.hunk_idx);
    let row_is_current = left_is_current || right_is_current;

    // Old line number
    let old_lineno = left.and_then(|(_, l)| l.old_lineno);
    render_sbs_line_number(ui, old_lineno, ctx.dc.gutter_color);

    // Old content
    let left_style = SbsCellStyle {
        highlight_kind: DiffLineKind::Deletion,
        highlight_text: ctx.dc.red_text,
        highlight_bg: ctx.dc.red_bg,
        context_text: ctx.dc.context_text,
    };
    render_sbs_content_cell(
        ui,
        left,
        left_is_current,
        ctx.query_lower,
        &left_style,
        ctx.colors,
    );

    // Separator
    let sep_resp = ui.label(egui::RichText::new("\u{2502}").monospace().color(sep_color));
    if row_is_current {
        sep_resp.scroll_to_me(Some(egui::Align::Center));
    }

    // New line number
    let new_lineno = right.and_then(|(_, l)| l.new_lineno);
    render_sbs_line_number(ui, new_lineno, ctx.dc.gutter_color);

    // New content
    let right_style = SbsCellStyle {
        highlight_kind: DiffLineKind::Addition,
        highlight_text: ctx.dc.green_text,
        highlight_bg: ctx.dc.green_bg,
        context_text: ctx.dc.context_text,
    };
    render_sbs_content_cell(
        ui,
        right,
        right_is_current,
        ctx.query_lower,
        &right_style,
        ctx.colors,
    );
}

// ---------------------------------------------------------------------------
// Side-by-side pair building
// ---------------------------------------------------------------------------

/// A side-by-side pair with optional original line indices (borrows from the hunk).
#[cfg(test)]
type SbsPair<'a> = (Option<(usize, &'a DiffLine)>, Option<(usize, &'a DiffLine)>);

/// Build index-only side-by-side pairs at parse time (avoids recomputing every frame).
fn build_sbs_pair_indices(lines: &[DiffLine]) -> Vec<(Option<usize>, Option<usize>)> {
    let mut pairs = Vec::new();
    let mut i = 0;

    while i < lines.len() {
        match lines[i].kind {
            DiffLineKind::Context => {
                pairs.push((Some(i), Some(i)));
                i += 1;
            }
            DiffLineKind::Deletion => {
                let mut dels = Vec::new();
                while i < lines.len() && lines[i].kind == DiffLineKind::Deletion {
                    dels.push(i);
                    i += 1;
                }
                let mut adds = Vec::new();
                while i < lines.len() && lines[i].kind == DiffLineKind::Addition {
                    adds.push(i);
                    i += 1;
                }
                let max_len = dels.len().max(adds.len());
                for j in 0..max_len {
                    pairs.push((dels.get(j).copied(), adds.get(j).copied()));
                }
            }
            DiffLineKind::Addition => {
                pairs.push((None, Some(i)));
                i += 1;
            }
        }
    }

    pairs
}

#[cfg(test)]
fn build_side_by_side_pairs(lines: &[DiffLine]) -> Vec<SbsPair<'_>> {
    let indices = build_sbs_pair_indices(lines);
    indices
        .into_iter()
        .map(|(left, right)| {
            (
                left.map(|idx| (idx, &lines[idx])),
                right.map(|idx| (idx, &lines[idx])),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_empty_diff() {
        let parsed = parse_unified_diff("");
        assert!(parsed.files.is_empty());
    }

    #[test]
    fn parse_single_file_diff() {
        let diff = "\
--- a/src/main.rs
+++ b/src/main.rs
@@ -1,3 +1,4 @@
 fn main() {
-    println!(\"old\");
+    println!(\"new\");
+    println!(\"extra\");
 }
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].new_path, "src/main.rs");
        assert_eq!(parsed.files[0].hunks.len(), 1);
        let hunk = &parsed.files[0].hunks[0];
        assert_eq!(hunk.lines.len(), 5);
        assert_eq!(
            hunk.lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Addition)
                .count(),
            2
        );
        assert_eq!(
            hunk.lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Deletion)
                .count(),
            1
        );
    }

    #[test]
    fn parse_multi_file_diff() {
        let diff = "\
--- a/a.rs
+++ b/a.rs
@@ -1,1 +1,1 @@
-old_a
+new_a
--- a/b.rs
+++ b/b.rs
@@ -1,1 +1,1 @@
-old_b
+new_b
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].new_path, "a.rs");
        assert_eq!(parsed.files[1].new_path, "b.rs");
    }

    #[test]
    fn parse_keeps_deleted_lines_that_look_like_file_headers() {
        // Deleting a `-- ` comment renders as `--- ...` in the hunk body; it
        // must stay hunk content, not terminate the hunk as a file header.
        let diff = "\
--- a/query.sql
+++ b/query.sql
@@ -1,3 +1,3 @@
 SELECT 1;
--- a/not_a_file.rs
+-- new comment
 SELECT 2;
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].new_path, "query.sql");
        let hunk = &parsed.files[0].hunks[0];
        assert_eq!(hunk.lines.len(), 4);
        assert_eq!(hunk.lines[1].kind, DiffLineKind::Deletion);
        assert_eq!(hunk.lines[1].content, "-- a/not_a_file.rs");
        assert_eq!(hunk.lines[2].kind, DiffLineKind::Addition);
        assert_eq!(hunk.lines[2].content, "-- new comment");
    }

    #[test]
    fn parse_header_pair_lookalike_does_not_split_file() {
        // A deleted `-- a/x` plus an added `++ b/y` reproduce an exact
        // `--- a/` / `+++ b/` header pair inside the hunk body; the following
        // real file must still be recognised once the hunk budget is spent.
        let diff = "\
--- a/notes.md
+++ b/notes.md
@@ -1,2 +1,2 @@
--- a/phantom.rs
+++ b/phantom.rs
 tail
--- a/real.rs
+++ b/real.rs
@@ -1,1 +1,1 @@
-x
+y
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].new_path, "notes.md");
        assert_eq!(parsed.files[0].hunks[0].lines.len(), 3);
        assert_eq!(parsed.files[1].new_path, "real.rs");
    }

    #[test]
    fn parse_multi_hunk_diff() {
        let diff = "\
--- a/f.rs
+++ b/f.rs
@@ -1,3 +1,3 @@
 line1
-old
+new
@@ -10,2 +10,2 @@
-ten_old
+ten_new
 eleven
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].hunks.len(), 2);
    }

    #[test]
    fn line_numbers_assigned_correctly() {
        let diff = "\
--- a/f.rs
+++ b/f.rs
@@ -5,3 +5,4 @@
 context
-removed
+added1
+added2
 context2
";
        let parsed = parse_unified_diff(diff);
        let lines = &parsed.files[0].hunks[0].lines;
        // Context at old:5, new:5
        assert_eq!(lines[0].old_lineno, Some(5));
        assert_eq!(lines[0].new_lineno, Some(5));
        // Deletion at old:6
        assert_eq!(lines[1].old_lineno, Some(6));
        assert_eq!(lines[1].new_lineno, None);
        // Addition at new:6
        assert_eq!(lines[2].old_lineno, None);
        assert_eq!(lines[2].new_lineno, Some(6));
        // Addition at new:7
        assert_eq!(lines[3].old_lineno, None);
        assert_eq!(lines[3].new_lineno, Some(7));
    }

    #[test]
    fn display_line_passes_short_lines_through() {
        let s = "fn main() {}";
        assert!(matches!(display_line(s), std::borrow::Cow::Borrowed(b) if b == s));
    }

    #[test]
    fn display_line_truncates_pathologically_long_lines() {
        let long = "x".repeat(MAX_DISPLAY_LINE_BYTES * 3);
        let out = display_line(&long);
        assert!(matches!(out, std::borrow::Cow::Owned(_)));
        // Truncated text stays small enough that egui layout is bounded.
        assert!(out.len() < MAX_DISPLAY_LINE_BYTES + 64);
        assert!(out.contains("line truncated"));
    }

    #[test]
    fn display_line_truncates_on_char_boundary() {
        // Multi-byte chars right at the cap must not panic or split a char.
        let s = "é".repeat(MAX_DISPLAY_LINE_BYTES);
        let _ = display_line(&s); // must not panic on a non-char-boundary cut
    }

    #[test]
    fn classify_hunk_line_addition() {
        let mut old = 10;
        let mut new = 20;
        let dl = classify_hunk_line("+added", &mut old, &mut new).unwrap();
        assert_eq!(dl.kind, DiffLineKind::Addition);
        assert_eq!(dl.content, "added");
        assert_eq!(dl.old_lineno, None);
        assert_eq!(dl.new_lineno, Some(20));
        assert_eq!(old, 10);
        assert_eq!(new, 21);
    }

    #[test]
    fn classify_hunk_line_deletion() {
        let mut old = 10;
        let mut new = 20;
        let dl = classify_hunk_line("-removed", &mut old, &mut new).unwrap();
        assert_eq!(dl.kind, DiffLineKind::Deletion);
        assert_eq!(dl.content, "removed");
        assert_eq!(dl.old_lineno, Some(10));
        assert_eq!(dl.new_lineno, None);
        assert_eq!(old, 11);
        assert_eq!(new, 20);
    }

    #[test]
    fn classify_hunk_line_context() {
        let mut old = 5;
        let mut new = 5;
        let dl = classify_hunk_line(" context line", &mut old, &mut new).unwrap();
        assert_eq!(dl.kind, DiffLineKind::Context);
        assert_eq!(dl.content, "context line");
        assert_eq!(dl.old_lineno, Some(5));
        assert_eq!(dl.new_lineno, Some(5));
        assert_eq!(old, 6);
        assert_eq!(new, 6);
    }

    #[test]
    fn classify_hunk_line_empty_is_context() {
        let mut old = 1;
        let mut new = 1;
        let dl = classify_hunk_line("", &mut old, &mut new).unwrap();
        assert_eq!(dl.kind, DiffLineKind::Context);
        assert_eq!(dl.content, "");
    }

    #[test]
    fn classify_hunk_line_unrecognized_returns_none() {
        let mut old = 1;
        let mut new = 1;
        assert!(classify_hunk_line("No newline at end of file", &mut old, &mut new).is_none());
    }

    #[test]
    fn count_file_changes_mixed() {
        let file = FileDiff {
            old_path: "test.rs".into(),
            new_path: "test.rs".into(),
            hunks: {
                let lines = vec![
                    DiffLine {
                        kind: DiffLineKind::Context,
                        old_lineno: Some(1),
                        new_lineno: Some(1),
                        content: "ctx".into(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Deletion,
                        old_lineno: Some(2),
                        new_lineno: None,
                        content: "old".into(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Addition,
                        old_lineno: None,
                        new_lineno: Some(2),
                        content: "new1".into(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Addition,
                        old_lineno: None,
                        new_lineno: Some(3),
                        content: "new2".into(),
                    },
                ];
                let sbs_pairs = build_sbs_pair_indices(&lines);
                vec![DiffHunk {
                    header: "@@ -1,2 +1,3 @@".into(),
                    new_start: 1,
                    lines,
                    sbs_pairs,
                }]
            },
        };
        let (adds, dels) = count_file_changes(&file);
        assert_eq!(adds, 2);
        assert_eq!(dels, 1);
    }

    #[test]
    fn count_file_changes_empty() {
        let file = FileDiff {
            old_path: "empty.rs".into(),
            new_path: "empty.rs".into(),
            hunks: vec![],
        };
        let (adds, dels) = count_file_changes(&file);
        assert_eq!(adds, 0);
        assert_eq!(dels, 0);
    }

    #[test]
    fn toggle_collapsed_inserts_and_removes() {
        let mut set = HashSet::new();
        toggle_collapsed(&mut set, 3);
        assert!(set.contains(&3));
        toggle_collapsed(&mut set, 3);
        assert!(!set.contains(&3));
    }

    #[test]
    fn build_side_by_side_pairs_context_lines() {
        let lines = vec![DiffLine {
            kind: DiffLineKind::Context,
            old_lineno: Some(1),
            new_lineno: Some(1),
            content: "same".into(),
        }];
        let pairs = build_side_by_side_pairs(&lines);
        assert_eq!(pairs.len(), 1);
        assert!(pairs[0].0.is_some());
        assert!(pairs[0].1.is_some());
    }

    #[test]
    fn build_side_by_side_pairs_deletion_addition() {
        let lines = vec![
            DiffLine {
                kind: DiffLineKind::Deletion,
                old_lineno: Some(1),
                new_lineno: None,
                content: "old".into(),
            },
            DiffLine {
                kind: DiffLineKind::Addition,
                old_lineno: None,
                new_lineno: Some(1),
                content: "new".into(),
            },
        ];
        let pairs = build_side_by_side_pairs(&lines);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.unwrap().1.content, "old");
        assert_eq!(pairs[0].1.unwrap().1.content, "new");
    }

    #[test]
    fn build_side_by_side_pairs_unbalanced() {
        let lines = vec![
            DiffLine {
                kind: DiffLineKind::Deletion,
                old_lineno: Some(1),
                new_lineno: None,
                content: "a".into(),
            },
            DiffLine {
                kind: DiffLineKind::Deletion,
                old_lineno: Some(2),
                new_lineno: None,
                content: "b".into(),
            },
            DiffLine {
                kind: DiffLineKind::Addition,
                old_lineno: None,
                new_lineno: Some(1),
                content: "c".into(),
            },
        ];
        let pairs = build_side_by_side_pairs(&lines);
        assert_eq!(pairs.len(), 2);
        assert!(pairs[0].0.is_some());
        assert!(pairs[0].1.is_some());
        assert!(pairs[1].0.is_some());
        assert!(pairs[1].1.is_none());
    }

    #[test]
    fn parse_jj_git_format_diff() {
        let diff = "\
diff --git a/file1.txt b/file1.txt
index 7898192261..0f7bc76605 100644
--- a/file1.txt
+++ b/file1.txt
@@ -1,1 +1,2 @@
 a
+c
diff --git a/file2.txt b/file2.txt
new file mode 100644
index 0000000000..6178079822
--- /dev/null
+++ b/file2.txt
@@ -0,0 +1,1 @@
+b
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 2);
        assert_eq!(parsed.files[0].new_path, "file1.txt");
        assert_eq!(parsed.files[1].new_path, "file2.txt");
        assert_eq!(parsed.files[0].hunks.len(), 1);
        assert_eq!(parsed.files[1].hunks.len(), 1);
        assert_eq!(parsed.files[0].hunks[0].lines.len(), 2);
        assert_eq!(parsed.files[1].hunks[0].lines.len(), 1);
    }

    #[test]
    fn deleted_file_display_path_uses_previous_name() {
        let diff = "\
--- a/old_name.rs
+++ /dev/null
@@ -1,1 +0,0 @@
-gone
";
        let parsed = parse_unified_diff(diff);
        assert_eq!(parsed.files.len(), 1);
        assert_eq!(parsed.files[0].new_path, "/dev/null");
        assert_eq!(parsed.files[0].old_path, "old_name.rs");
        // Header should show the previous name rather than /dev/null.
        assert_eq!(parsed.files[0].display_path(), "old_name.rs");
    }
}
