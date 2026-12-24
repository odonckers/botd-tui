//! A read-only view for requests longer than the visible conversation.
use crate::{Data, Model, Overlay, theme, transcript, view};
use botd_client::domain::{Request, RequestDetails};
use ratatui::{
    Frame,
    text::Span,
    widgets::{Clear, Paragraph},
};
use unicode_width::UnicodeWidthChar;

pub fn current<'a>(model: &Model, data: &Data<'a>) -> Option<&'a Request> {
    let Overlay::Review {
        thread, request, ..
    } = model.overlay.as_ref()?
    else {
        return None;
    };
    let live = data.mirror(model)?.stream.thread()?;
    transcript::open_request(live).filter(|r| live.id() == *thread && r.id() == *request)
}

// Keep spaces at soft wraps. Dropping one can change a command or a line of code.
pub(super) fn append(rows: &mut Vec<String>, text: &str, width: usize) {
    let mut row = String::new();
    let mut used = 0;
    for c in text.chars() {
        if c == '\n' {
            rows.push(std::mem::take(&mut row));
            used = 0;
            continue;
        }
        let unsafe_char =
            c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}');
        let mut push = |ch: char| {
            let size = ch.width().unwrap_or_default();
            if used + size > width && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
                used = 0;
            }
            row.push(ch);
            used += size;
        };
        if unsafe_char {
            c.escape_debug().for_each(push);
        } else {
            push(c);
        }
    }
    rows.push(row);
}

pub fn lines(request: &Request, width: u16) -> Vec<String> {
    let mut rows = Vec::new();
    let width = usize::from(width.max(1));
    match request.details() {
        RequestDetails::Approval { summary, .. } => append(&mut rows, summary, width),
        RequestDetails::Question { questions } => {
            for q in questions {
                append(&mut rows, &q.prompt, width);
            }
        }
    }
    rows
}

pub fn draw(frame: &mut Frame, model: &Model, data: &Data, layout: &view::Layout) {
    let Some(Overlay::Review { scroll, .. }) = model.overlay else {
        return;
    };
    let (Some(area), Some(request)) = (layout.overlay, current(model, data)) else {
        return;
    };
    let inner = layout.overlay_rows;
    let rows = lines(request, inner.width);
    let height = usize::from(inner.height);
    let start = scroll.min(rows.len().saturating_sub(height));
    let end = (start + height).min(rows.len());
    let title = format!(" Review  {}-{end}/{} ", (start + 1).min(end), rows.len());
    frame.render_widget(Clear, area);
    frame.render_widget(
        view::pane(model.look)
            .border_style(theme::focused_border())
            .title(Span::styled(
                view::clip(&title, area.width.saturating_sub(2)),
                theme::attention(),
            )),
        area,
    );
    frame.render_widget(Paragraph::new(rows[start..end].join("\n")), inner);
}

#[cfg(test)]
mod tests {
    #[test]
    fn wraps_keep_spaces_and_make_terminal_controls_visible() {
        let mut rows = Vec::new();
        super::append(&mut rows, "ab   c\n\x1b\t\u{202e}", 3);
        assert_eq!(&rows[..2], ["ab ", "  c"]);
        assert_eq!(rows[2..].concat(), r"\u{1b}\t\u{202e}");
    }
}
