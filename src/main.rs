use anyhow::Result;
use api_bench::ui::{
    HistogramRenderer, HistoryManager, LogBuffer, history, log_info, set_global_history_manager,
    set_global_log_buffer, spawn_sample_data_threads,
};
use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use ratatui::{
    Frame, Terminal,
    backend::{Backend, CrosstermBackend},
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListItem, Paragraph, Wrap},
};
use rust_decimal::Decimal;
use std::io;
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Debug)]
struct AppState {
    // Spawner parameters
    spawner_rate: Decimal,
    auth_tokens: usize,

    // Executor parameters
    concurrency: usize,
    rate_limit: Decimal,
    use_dampener: bool,

    // UI state
    selected_param: usize,
    running: bool,
    show_help: bool,
    spawner_paused: bool,
    help_scroll_offset: usize,
    help_scroll_line: usize,
    log_scroll_offset: usize,

    // Statistics
    logs: Arc<Mutex<LogBuffer>>,
    stats: AppStats,
}

#[derive(Debug)]
struct AppStats {
    changed: Arc<Mutex<bool>>,
}

impl Default for AppStats {
    fn default() -> Self {
        Self {
            changed: Arc::new(Mutex::new(false)),
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        let history = Arc::new(Mutex::new(HistoryManager::new()));
        let logs = Arc::new(Mutex::new(LogBuffer::new()));
        let changed = Arc::new(Mutex::new(false));

        // Setup global managers
        set_global_history_manager(Arc::clone(&history));
        set_global_log_buffer(Arc::clone(&logs));

        spawn_sample_data_threads(Arc::clone(&changed));

        let mut stats = AppStats::default();
        stats.changed = changed;

        // Add initial log entry
        log_info("API Bench TUI started");

        Self {
            spawner_rate: Decimal::from(25),
            auth_tokens: 3,
            concurrency: 5,
            rate_limit: Decimal::from(10),
            use_dampener: true,
            selected_param: 0,
            running: false,
            show_help: false,
            spawner_paused: false,
            help_scroll_offset: 0,
            help_scroll_line: 0,
            log_scroll_offset: 0,
            logs,
            stats,
        }
    }
}

fn main() -> Result<()> {
    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Create app and run
    let app = AppState::default();
    let res = run_app(&mut terminal, app);

    // Restore terminal
    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;

    if let Err(err) = res {
        println!("{err:?}");
    }

    Ok(())
}

fn run_app<B: Backend>(terminal: &mut Terminal<B>, mut app: AppState) -> Result<()> {
    // Draw initial UI
    terminal.draw(|f| ui(f, &app))?;

    loop {
        // Check stats changes
        let should_redraw = {
            let mut changed = app.stats.changed.lock().unwrap();
            let data_changed = *changed;
            *changed = false;
            data_changed
        };

        if should_redraw {
            terminal.draw(|f| ui(f, &app))?;
        }

        if event::poll(Duration::from_millis(16))? {
            // ~60 FPS
            if let Event::Key(key) = event::read()? {
                match key.code {
                    KeyCode::Char('q') => return Ok(()),
                    KeyCode::Up | KeyCode::Char('k') => {
                        if app.show_help {
                            if app.help_scroll_line > 0 {
                                app.help_scroll_line -= 1;
                            }
                        } else if app.selected_param > 0 {
                            app.selected_param -= 1;
                        }
                    }
                    KeyCode::PageUp => {
                        if app.log_scroll_offset > 0 {
                            app.log_scroll_offset = app.log_scroll_offset.saturating_sub(10);
                        }
                    }
                    KeyCode::PageDown => {
                        let total_logs = app.logs.lock().unwrap().len();
                        app.log_scroll_offset = (app.log_scroll_offset + 10).min(total_logs);
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        if app.show_help {
                            app.help_scroll_line += 1;
                        } else if app.selected_param < 4 {
                            app.selected_param += 1;
                        }
                    }
                    KeyCode::Char('+') | KeyCode::Char('=') => {
                        adjust_parameter(&mut app, true);
                    }
                    KeyCode::Char('-') => {
                        adjust_parameter(&mut app, false);
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        if app.show_help {
                            app.help_scroll_offset += 1;
                        } else if app.selected_param == 4 {
                            app.use_dampener = true;
                        } else {
                            adjust_parameter(&mut app, true);
                        }
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        if app.show_help {
                            if app.help_scroll_offset > 0 {
                                app.help_scroll_offset -= 1;
                            }
                        } else if app.selected_param == 4 {
                            app.use_dampener = false;
                        } else {
                            adjust_parameter(&mut app, false);
                        }
                    }
                    KeyCode::Enter => {
                        // Apply changes (restart request flow)
                        app.running = false;
                        log_info("Parameters applied, benchmark restarted");
                        app.running = true;
                    }
                    KeyCode::Char(' ') => {
                        if app.selected_param == 4 {
                            app.use_dampener = !app.use_dampener;
                        }
                    }
                    KeyCode::Char('r') => {
                        // Reset stats only
                        history().lock().unwrap().reset();
                        log_info("Stats reset");
                    }
                    KeyCode::Char('p') => {
                        app.spawner_paused = !app.spawner_paused;
                        log_info(format!(
                            "Spawner {}",
                            if app.spawner_paused {
                                "paused"
                            } else {
                                "resumed"
                            }
                        ));
                    }
                    KeyCode::Char('?') => {
                        app.show_help = !app.show_help;
                    }
                    _ => {}
                }
            }
        } else {
            // No events, check for changes again
            continue;
        }
    }
}

fn adjust_parameter(app: &mut AppState, increase: bool) {
    let delta = if increase { 1 } else { -1 };

    match app.selected_param {
        0 => {
            // Spawner rate
            let new_rate = app.spawner_rate + Decimal::from(delta * 5);
            if new_rate >= Decimal::ZERO {
                app.spawner_rate = new_rate;
            }
        }
        1 => {
            // Auth tokens
            if increase && app.auth_tokens < 20 {
                app.auth_tokens += 1;
            } else if !increase && app.auth_tokens > 1 {
                app.auth_tokens -= 1;
            }
        }
        2 => {
            // Concurrency
            if increase && app.concurrency < 20 {
                app.concurrency += 1;
            } else if !increase && app.concurrency > 1 {
                app.concurrency -= 1;
            }
        }
        3 => {
            // Rate limit
            let new_rate = app.rate_limit + Decimal::from(delta);
            if new_rate >= Decimal::ONE {
                app.rate_limit = new_rate;
            }
        }
        _ => {}
    }
}

fn ui(f: &mut Frame, app: &AppState) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(2)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(23),
            Constraint::Min(0),
        ])
        .split(f.size());

    // Split the second chunk for parameters/help and graph
    let top_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(30), Constraint::Percentage(70)])
        .split(chunks[1]);

    // Split the left panel for parameters and stats
    let left_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(12), Constraint::Min(0)])
        .split(top_chunks[0]);

    // Title
    let title = Paragraph::new("API Bench - Real-time Parameter Control")
        .style(
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )
        .alignment(Alignment::Center)
        .block(Block::default().borders(Borders::ALL));
    f.render_widget(title, chunks[0]);

    // Parameters or Help panel
    if app.show_help {
        render_help(f, top_chunks[0], app);
    } else {
        render_parameters(f, left_chunks[0], app);
        render_stats(f, left_chunks[1], app);
    }

    // RPS Graph
    HistogramRenderer::render(f, top_chunks[1]);

    // Log panel
    render_log(f, chunks[2], app);
}

fn render_parameters(f: &mut Frame, area: Rect, app: &AppState) {
    let title = if app.spawner_paused {
        "Parameters (SPAWNER PAUSED - Press p to resume)"
    } else {
        "Parameters (Press ? for help)"
    };

    let block = Block::default().title(title).borders(Borders::ALL);

    let params = vec![
        ListItem::new(Line::from(vec![
            Span::raw("  Spawner Rate:    "),
            Span::styled(
                format!("{} req/s", app.spawner_rate),
                if app.selected_param == 0 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Green)
                },
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::raw("  Auth Tokens:     "),
            Span::styled(
                format!("{}", app.auth_tokens),
                if app.selected_param == 1 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Green)
                },
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::raw("  Concurrency:     "),
            Span::styled(
                format!("{} threads", app.concurrency),
                if app.selected_param == 2 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Green)
                },
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::raw("  Rate Limit:      "),
            Span::styled(
                format!("{} req/s", app.rate_limit),
                if app.selected_param == 3 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Green)
                },
            ),
        ])),
        ListItem::new(Line::from(vec![
            Span::raw("  Use Dampener:    "),
            Span::styled(
                if app.use_dampener {
                    "Enabled"
                } else {
                    "Disabled"
                },
                if app.selected_param == 4 {
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else if app.use_dampener {
                    Style::default().fg(Color::Green)
                } else {
                    Style::default().fg(Color::Red)
                },
            ),
        ])),
    ];

    let list = List::new(params).block(block);
    f.render_widget(list, area);

    // Selection indicator
    if app.selected_param < 5 {
        let indicator_y = area.y + 1 + app.selected_param as u16;
        let indicator = Paragraph::new(">").style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        );
        let indicator_area = Rect {
            x: area.x + 1,
            y: indicator_y,
            width: 1,
            height: 1,
        };
        f.render_widget(indicator, indicator_area);
    }
}

fn render_log(f: &mut Frame, area: Rect, app: &AppState) {
    let log_height = area.height as usize;
    let available_lines = log_height.saturating_sub(2); // Account for borders
    let total_logs = app.logs.lock().unwrap().len();

    let start_index = app
        .log_scroll_offset
        .min(total_logs.saturating_sub(available_lines));
    let end_index = (start_index + available_lines).min(total_logs);

    let logs_to_show = if total_logs > 0 {
        let all_logs = app.logs.lock().unwrap().get_recent(total_logs);
        all_logs
            .into_iter()
            .skip(start_index)
            .take(end_index - start_index)
            .map(Line::from)
            .collect()
    } else {
        vec![Line::from("No log entries")]
    };

    let log_text = Text::from(logs_to_show);

    let log = Paragraph::new(log_text)
        .alignment(Alignment::Left)
        .block(Block::default().title("Log").borders(Borders::ALL))
        .wrap(Wrap { trim: true });

    f.render_widget(log, area);
}

fn render_stats(f: &mut Frame, area: Rect, app: &AppState) {
    use api_bench::ui::history;

    let binding = history();
    let mut hist = binding.lock().unwrap();

    let (spawner_1m, spawner_avg) = hist.spawner_rate();
    let (retry_1m, retry_avg) = hist.retry_rate();
    let (error_1m, error_avg) = hist.error_rate();
    let (req_lat_1m, req_lat_avg) = hist.request_latency_rate();
    let (resp_lat_1m, resp_lat_avg) = hist.response_latency_rate();

    // Calculate per-token and per-thread rates
    let tokens = app.auth_tokens as f64;
    let threads = app.concurrency as f64;

    drop(hist);

    let stats_text = Text::from(vec![
        Line::from(format!(
            "Spawner rate:     {:.1} / {:.1}",
            spawner_1m, spawner_avg
        )),
        Line::from(format!(
            "Per-token rate:   {:.1} / {:.1}",
            spawner_1m.to_string().parse::<f64>().unwrap_or(0.0) / tokens.max(1.0),
            spawner_avg.to_string().parse::<f64>().unwrap_or(0.0) / tokens.max(1.0)
        )),
        Line::from(format!(
            "Per-thread rate:  {:.1} / {:.1}",
            spawner_1m.to_string().parse::<f64>().unwrap_or(0.0) / threads.max(1.0),
            spawner_avg.to_string().parse::<f64>().unwrap_or(0.0) / threads.max(1.0)
        )),
        Line::from(format!(
            "Request latency:  {:.0}ms / {:.0}ms",
            req_lat_1m, req_lat_avg
        )),
        Line::from(format!(
            "Response latency: {:.0}ms / {:.0}ms",
            resp_lat_1m, resp_lat_avg
        )),
        Line::from(format!(
            "Retry rate:       {:.1} / {:.1}",
            retry_1m, retry_avg
        )),
        Line::from(format!(
            "Error rate:       {:.1} / {:.1}",
            error_1m, error_avg
        )),
        Line::from(format!(
            "Response rate:    {:.1} / {:.1}",
            spawner_1m, spawner_avg
        )),
    ]);

    let stats = Paragraph::new(stats_text).block(
        Block::default()
            .title("Stats 1m/avg (Reset r)")
            .borders(Borders::ALL),
    );

    f.render_widget(stats, area);
}

fn render_help(f: &mut Frame, area: Rect, app: &AppState) {
    let help_lines = vec![
        "Controls:",
        "  ↑↓/jk     Navigate parameters",
        "  +/-       Increase/decrease values",
        "  ←→/hl     Adjust values/toggle dampener (or scroll help)",
        "  Space     Toggle dampener",
        "  Enter     Apply changes",
        "  r         Start/stop benchmark",
        "  p         Pause/resume spawner",
        "  ?         Toggle help",
        "  q         Quit application",
        "",
        "Parameters:",
        "  Spawner Rate: Requests generated per second",
        "  Auth Tokens: Number of authentication tokens",
        "  Concurrency: Number of worker threads",
        "  Rate Limit: Maximum requests per second",
        "  Dampener: Adaptive rate adjustment",
        "",
        "Stats:",
        "  1m/avg format shows 1-minute average / global average",
        "  All rates are in requests per second",
        "  Latencies are in milliseconds",
        "  Retry/Error rates are percentages",
        "",
        "Usage:",
        "  1. Configure parameters in left panel",
        "  2. Press Enter to apply changes and start",
        "  3. Monitor RPS histogram and stats",
        "  4. Use 'p' to pause spawner without stopping workers",
        "  5. Use 'r' to reset stats and restart completely",
    ];

    let max_width = area.width as usize - 4; // Account for borders
    let max_line_len = help_lines
        .iter()
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0);
    let safe_scroll_offset = app.help_scroll_offset.min(max_line_len.saturating_sub(1));
    let safe_scroll_line = app.help_scroll_line.min(help_lines.len().saturating_sub(1));

    let max_visible_lines = (area.height as usize).saturating_sub(2);
    let end_line = (safe_scroll_line + max_visible_lines).min(help_lines.len());

    let visible_lines: Vec<Line> = help_lines
        .iter()
        .skip(safe_scroll_line)
        .take(end_line - safe_scroll_line)
        .map(|line| {
            let char_count = line.chars().count();
            if safe_scroll_offset >= char_count {
                Line::from("")
            } else {
                let chars: Vec<char> = line.chars().collect();
                let visible_chars: String = chars
                    .iter()
                    .skip(safe_scroll_offset)
                    .take(max_width)
                    .collect();
                Line::from(visible_chars)
            }
        })
        .collect();

    let help_text = Text::from(visible_lines);

    let scroll_indicator = if safe_scroll_offset > 0 || safe_scroll_line > 0 {
        format!(" (H:{} V:{})", safe_scroll_offset, safe_scroll_line)
    } else {
        String::new()
    };

    let help = Paragraph::new(help_text).block(
        Block::default()
            .title(format!("Help (Press ? to return){})", scroll_indicator))
            .borders(Borders::ALL),
    );

    f.render_widget(help, area);
}
