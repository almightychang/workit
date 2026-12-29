//! The pages a person sees before their first Work, each a picture: what a
//! Work holds, how Works are done with what is automated marked,
//! and the Desk to start from. Pictures are drawn at fixed columns, so a
//! screen too narrow for them gets their titles alone.

use ratatui::Frame as Screen;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line as Text, Span};
use ratatui::widgets::{Paragraph, Wrap};
use workit_protocol::Need;

use crate::app::{App, Page};
use crate::view::{BLOCKED, DIM, WAITING};

/// What is automated, and the Desk.
const AUTO: Color = Color::Cyan;
/// The pictures' width.
const WIDTH: u16 = 74;

pub fn draw(screen: &mut Screen, app: &App, page: Page, body: Rect, foot: Rect) {
    let mut lines = vec![title(page), Text::default(), Text::default()];
    if body.width >= WIDTH {
        lines.extend(match page {
            Page::Work => work(),
            Page::Flow => flow(),
            Page::Start => start(),
        });
    }
    if page == Page::Start {
        lines.extend([Text::default(), Text::default()]);
        lines.extend(invitation(app));
    }
    let width = body.width.min(WIDTH);
    let height = (lines.len() as u16).min(body.height);
    let area = Rect { x: body.x + (body.width - width) / 2, y: body.y + (body.height - height) / 2, width, height };
    screen.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), area);
    screen.render_widget(footer(app, page), foot);
    let at = Page::ALL.iter().position(|shown| *shown == page).unwrap_or(0) + 1;
    screen.render_widget(Text::styled(format!("{at}/{}", Page::ALL.len()), DIM).right_aligned(), foot);
}

fn title(page: Page) -> Text<'static> {
    match page {
        Page::Work => Text::styled("What is a Work", bold()),
        Page::Flow => placed(vec![(0, Span::styled("How Works are done", bold())), (62, Span::styled("◆ automated", AUTO))]),
        Page::Start => Text::styled("Start with [Space]", bold()),
    }
}

/// A Work, what it holds above it, the Works it relates to on either side,
/// and what it watches below.
fn work() -> Vec<Text<'static>> {
    let this = Style::new().fg(AUTO);
    let ends = |left: &'static str, middle: &'static str, right: &'static str| {
        placed(vec![(6, Span::raw(left)), (33, Span::styled(middle, this)), (64, Span::raw(right))])
    };
    let title = |at: u16, name: &'static str, fill: usize| {
        [(at, Span::raw("╭─ ")), (at + 3, Span::styled(name, bold())), (at + 3 + name.len() as u16, Span::raw(format!(" {}╮", "─".repeat(fill))))]
    };
    let inside = |at: u16, what: &'static str, width: u16| {
        let pad = (width - 2 - what.chars().count() as u16) / 2;
        [(at, Span::raw("│")), (at + 1 + pad, Span::styled(what, DIM)), (at + width - 1, Span::raw("│"))]
    };
    vec![
        placed([title(0, "brief", 17), title(29, "intelligence", 4), title(52, "workspace", 7)].concat()),
        placed([inside(0, "goal · criteria · notes", 27), inside(29, "agent · cpu · mem", 21), inside(52, "files · worktree", 21)].concat()),
        placed(vec![
            (0, Span::raw(format!("╰{0}┬{0}╯", "─".repeat(12)))),
            (29, Span::raw(format!("╰{0}┬{0}╯", "─".repeat(9)))),
            (52, Span::raw(format!("╰{0}┬{0}╯", "─".repeat(9)))),
        ]),
        placed(vec![(13, Span::raw("│")), (39, Span::raw("│")), (62, Span::raw("│"))]),
        placed(vec![(13, Span::raw(format!("╰{}┼{}╯", "─".repeat(25), "─".repeat(22))))]),
        placed(vec![(39, Span::raw("│"))]),
        ends("╭──────╮", "╭─────┴─────╮", "╭──────╮"),
        placed(vec![
            (6, Span::raw("│ Work │")),
            (14, Span::styled("── blocks ────────→", DIM)),
            (33, Span::styled("│ ", this)),
            (35, Span::styled("this Work", bold().fg(AUTO))),
            (44, Span::styled(" │", this)),
            (46, Span::styled("─ derives into ──→", DIM)),
            (64, Span::raw("│ Work │")),
        ]),
        ends("╰──────╯", "╰─────┬─────╯", "╰──────╯"),
        placed(vec![(39, Span::styled("│", DIM))]),
        placed(vec![(39, Span::styled("│ watches", DIM))]),
        placed(vec![(39, Span::styled("▼", DIM))]),
        placed(vec![(31, Span::raw("╭──────────────╮"))]),
        placed(vec![(31, Span::raw("│ PRs · issues │"))]),
        placed(vec![(31, Span::raw("╰──────────────╯"))]),
    ]
}

/// The statuses a Work moves through and what moves it along each step;
/// apart from them, the Inbox, where whatever needs a person waits.
fn flow() -> Vec<Text<'static>> {
    let (auto, dim, raw) = (|text| Span::styled(text, AUTO), |text| Span::styled(text, DIM), Span::raw);
    vec![
        placed(vec![
            (0, raw("╭─────────╮")),
            (13, dim("launch")),
            (21, raw("╭────────────╮")),
            (38, dim("PR")),
            (43, raw("╭──────────╮")),
            (56, auto("◆ merged")),
            (65, raw("╭──────╮")),
        ]),
        placed(vec![
            (0, raw("│ inbound │")),
            (11, dim("─────────→")),
            (21, raw("│ processing │")),
            (35, dim("───────→")),
            (43, raw("│ outbound │")),
            (55, auto("─────────→")),
            (65, raw("│ done │")),
        ]),
        placed(vec![(0, raw("╰─────────╯")), (21, raw("╰──┬─────────╯")), (43, raw("╰─────┬────╯")), (65, raw("╰──────╯"))]),
        placed(vec![(24, auto("▲")), (49, auto("│"))]),
        placed(vec![(24, auto("│")), (49, auto("│"))]),
        placed(vec![(24, auto("╰─◆ updates in PR/issue ─╯"))]),
        Text::default(),
        Text::default(),
        placed(vec![(14, raw("╭─ ")), (17, Span::styled("Inbox", bold())), (22, Span::raw(format!(" {}╮", "─".repeat(37))))]),
        placed(vec![(14, raw("│")), (16, auto("◆ an agent waits for you")), (43, auto("◆ a Work is done")), (60, raw("│"))]),
        placed(vec![(14, Span::raw(format!("╰{}╯", "─".repeat(45))))]),
        Text::styled("Check here; nothing else needs you.", DIM).centered(),
    ]
}

/// Where a person talks: to the Desk, which makes and launches Works, and
/// inside each Work, to its own agent.
fn start() -> Vec<Text<'static>> {
    let desk = Style::new().fg(AUTO);
    let (dim, raw) = (|text| Span::styled(text, DIM), Span::raw);
    let line = |rest: Vec<(u16, Span<'static>)>| placed([vec![(5, raw("│"))], rest].concat());
    let at_works = |text: &'static str, style: Style| [25, 43, 61].map(|at| (at, Span::styled(text, style))).to_vec();
    let works = |pieces: Vec<(u16, Span<'static>)>| line([18, 36, 54].iter().flat_map(|at| pieces.iter().map(move |(by, span)| (at + by, span.clone()))).collect());
    vec![
        placed(vec![
            (2, raw("╭─────╮")),
            (11, Span::styled("[Space] talk", bold())),
            (26, Span::styled("╭─ ", desk)),
            (29, Span::styled("Desk", bold().fg(AUTO))),
            (33, Span::styled(format!(" {}╮", "─".repeat(26)), desk)),
        ]),
        placed(vec![
            (2, raw("│ ")),
            (4, Span::styled("you", bold())),
            (7, raw(" │")),
            (9, raw("────────────────→")),
            (26, Span::styled("│", desk)),
            (28, dim("the agent that runs your agents")),
            (60, Span::styled("│", desk)),
        ]),
        placed(vec![(2, raw("╰──┬──╯")), (26, Span::styled(format!("╰{0}┬{0}╯", "─".repeat(16)), desk))]),
        line(vec![(43, Span::styled("│", desk)), (45, dim("creates · launches"))]),
        line(vec![(25, Span::styled(format!("╭{0}┼{0}╮", "─".repeat(17)), desk))]),
        line(at_works("▼", desk)),
        works(vec![(0, raw("╭─ ")), (3, Span::styled("Work", bold())), (7, raw(" ─────╮"))]),
        works(vec![(0, raw("│")), (4, Span::styled("agent", bold())), (13, raw("│"))]),
        works(vec![(0, raw("╰────────────╯"))]),
        line(at_works("▲", Style::new())),
        line(at_works("│", Style::new())),
        placed(vec![(5, Span::raw(format!("╰{}┴{}┴{}╯", "─".repeat(19), "─".repeat(17), "─".repeat(17))))]),
        placed(vec![(15, Span::styled("[Enter]", bold())), (22, dim(" on a Work: talk to its agent, inside it"))]),
    ]
}

/// The way into the Desk, or what keeps it shut; what only weakens workit
/// is shown beside it.
fn invitation(app: &App) -> Vec<Text<'static>> {
    let blocked = app.problems.iter().any(|problem| problem.blocks);
    let invite = (!blocked).then(|| Text::styled("Press [Space] anytime to talk to the Desk", bold()).centered());
    invite.into_iter().chain(app.problems.iter().map(problem)).collect()
}

fn problem(problem: &Need) -> Text<'static> {
    let color = if problem.blocks { BLOCKED } else { WAITING };
    Text::from(vec![Span::styled(format!("✗ {}", problem.what), color), Span::styled(format!(" — {}", problem.fix), DIM)])
}

fn footer(app: &App, page: Page) -> Text<'static> {
    if let Some(notice) = &app.notice {
        return Text::styled(notice.clone(), BLOCKED);
    }
    let keys = match page {
        Page::Work => "[Space] next  [q] quit",
        Page::Flow => "[Space] next  [Backspace] back  [q] quit",
        Page::Start => "[Space] Desk  [Backspace] back  [q] quit",
    };
    Text::styled(keys, DIM)
}

/// The spans, each starting at its column.
fn placed(spans: Vec<(u16, Span<'static>)>) -> Text<'static> {
    let mut line = Vec::new();
    let mut column = 0;
    for (at, span) in spans {
        line.push(Span::raw(" ".repeat(usize::from(at.saturating_sub(column)))));
        column = at.max(column) + span.width() as u16;
        line.push(span);
    }
    Text::from(line)
}

fn bold() -> Style {
    Style::new().add_modifier(Modifier::BOLD)
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use workit_protocol::{Ask, Overview, Reply};

    use super::*;
    use crate::app::Input;

    fn drawn(app: &App, width: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, 36)).unwrap();
        terminal.draw(|screen| crate::view::draw(screen, app, 0)).unwrap();
        let buffer = terminal.backend().buffer();
        (0..36).map(|y| (0..width).map(|x| buffer[(x, y)].symbol()).collect::<String>().trim_end().to_owned() + "\n").collect()
    }

    fn landing() -> App {
        let mut app = App::default();
        app.receive(Ask::Overview, Reply::Overview(Overview { desk: None, works: Vec::new(), limits: None }));
        app
    }

    #[test]
    fn the_pages_draw_a_work_how_works_are_done_then_the_desk() {
        let mut app = landing();
        let work = drawn(&app, 100);
        assert!(work.contains("│ Work │── blocks ────────→│ this Work │─ derives into ──→│ Work │"));
        assert!(work.contains("│ PRs · issues │"));
        app.update(Input::Desk);
        let flow = drawn(&app, 100);
        assert!(flow.contains("│ inbound │─────────→│ processing │───────→│ outbound │─────────→│ done │"));
        assert!(flow.contains("╰─◆ updates in PR/issue ─╯"));
        assert!(flow.contains("│ ◆ an agent waits for you   ◆ a Work is done │"));
        app.update(Input::Desk);
        let start = drawn(&app, 100);
        assert!(start.contains("│ you │────────────────→│ the agent that runs your agents │"));
        assert!(start.contains("│   agent    │"));
        assert!(start.contains("[Enter] on a Work: talk to its agent, inside it"));
        assert!(start.contains("Press [Space] anytime to talk to the Desk"));
        assert!(start.contains("3/3"));
    }

    #[test]
    fn a_narrow_screen_keeps_the_titles_and_drops_the_pictures() {
        let text = drawn(&landing(), 60);
        assert!(text.contains("What is a Work") && !text.contains("this Work"));
    }

    #[test]
    fn a_problem_that_blocks_takes_the_place_of_the_desk_s_invitation() {
        let mut app = landing();
        app.problems = vec![Need { what: "bwrap".into(), fix: "install bubblewrap".into(), blocks: true, met: false }];
        app.page = Some(Page::Start);
        let start = drawn(&app, 100);
        assert!(start.contains("✗ bwrap — install bubblewrap") && !start.contains("Press [Space]"));
    }
}
