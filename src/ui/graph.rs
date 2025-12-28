use crate::ui::history;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Paragraph},
};
use rust_decimal::Decimal;
use std::convert::TryInto;

pub struct HistogramRenderer;

impl HistogramRenderer {
    pub fn render(f: &mut Frame, area: Rect) {
        let graph_area = area;
        let max_height = (graph_area.height as usize).saturating_sub(4); // Account for borders and time axis
        let graph_width = (graph_area.width as usize).saturating_sub(7); // Account for Y-axis labels

        if max_height == 0 || graph_width == 0 {
            return;
        }

        // Get data for the available width (seconds)
        let binding = history();
        let mut hist = binding.lock().unwrap();
        let rps_data = hist.get_rps_data(graph_width);
        let retry_data = hist.get_retry_data(graph_width);
        let error_data = hist.get_error_data(graph_width);

        // Get 1-second-ago request count for bottom-right display
        let one_sec_ago_requests = if rps_data.len() >= 2 {
            rps_data[rps_data.len() - 2].unwrap_or(Decimal::ZERO)
        } else {
            Decimal::ZERO
        };

        // Get 1-minute totals for title
        let requests_total = hist.get_requests_total();
        let retries_total = hist.get_retries_total();
        let errors_total = hist.get_errors_total();

        // Find max value for scaling
        let max_rps = rps_data
            .iter()
            .filter_map(|v| *v)
            .fold(Decimal::ZERO, |acc, val| if val > acc { val } else { acc });

        let max_rps_f64 = max_rps.to_string().parse::<f64>().unwrap_or(1.0);

        // Calculate axis labels using power of 2 scaling
        let axis_max = (max_rps_f64 * 0.9) as u64;
        let power_of_2 = if axis_max > 0 {
            2_u64.pow((axis_max as f64).log2().floor() as u32)
        } else {
            1
        };
        let mid_value = power_of_2 / 2;

        // Calculate positions for labels
        let max_label_pos = 0; // Top shows actual max
        let power_of_2_pos = max_height
            .saturating_sub(((power_of_2 as f64 / max_rps_f64) * max_height as f64) as usize);
        let mid_value_pos = max_height
            .saturating_sub(((mid_value as f64 / max_rps_f64) * max_height as f64) as usize);

        let sub_blocks = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];

        let mut spans = Vec::new();

        // Create histogram columns
        for i in 0..graph_width {
            let rps = rps_data.get(i).and_then(|v| *v).unwrap_or(Decimal::ZERO);
            let retries = retry_data.get(i).and_then(|v| *v).unwrap_or(Decimal::ZERO);
            let errors = error_data.get(i).and_then(|v| *v).unwrap_or(Decimal::ZERO);

            let rps_f64 = rps.to_string().parse::<f64>().unwrap_or(0.0);
            let retries_f64 = retries.to_string().parse::<f64>().unwrap_or(0.0);
            let errors_f64 = errors.to_string().parse::<f64>().unwrap_or(0.0);

            // Calculate precise height for RPS with sub-block precision
            let rps_precise_height = if max_rps_f64 > 0.0 {
                (rps_f64 / max_rps_f64) * (max_height as f64 * 8.0)
            } else {
                0.0
            };

            let rps_full_blocks = (rps_precise_height / 8.0).floor() as usize;
            let rps_remainder = (rps_precise_height % 8.0) as usize;

            // Calculate heights for retries and errors (full blocks only, rounded up)
            let retry_height = if retries > Decimal::ZERO {
                if max_rps_f64 > 0.0 {
                    ((retries_f64 / max_rps_f64) * max_height as f64).ceil() as usize
                } else {
                    1
                }
            } else {
                0
            };

            let error_height = if errors > Decimal::ZERO {
                if max_rps_f64 > 0.0 {
                    ((errors_f64 / max_rps_f64) * max_height as f64).ceil() as usize
                } else {
                    1
                }
            } else {
                0
            };

            // Create column
            let mut column = vec![' '; max_height];

            // Fill RPS with full blocks first
            for j in 0..rps_full_blocks.min(max_height) {
                column[max_height - 1 - j] = '█';
            }

            // Add partial block for RPS precision
            if rps_remainder > 0 && rps_full_blocks < max_height {
                column[max_height - 1 - rps_full_blocks] =
                    sub_blocks[rps_remainder.saturating_sub(1)];
            }

            // Add colored spans for each row
            for (row, &ch) in column.iter().enumerate() {
                if spans.len() <= row {
                    spans.push(Vec::new());
                }

                let pos_from_bottom = max_height - 1 - row;
                let mut color = Color::White;
                let mut character = ch;

                // Overlay errors (red, full blocks only)
                if pos_from_bottom < error_height {
                    color = Color::Red;
                    character = '█';
                }
                // Overlay retries (yellow, full blocks only)
                else if pos_from_bottom < error_height + retry_height {
                    color = Color::Yellow;
                    character = '█';
                }
                // Green RPS (can be sub-blocks or full blocks)
                else if ch != ' ' {
                    color = Color::Green;
                    // character stays as ch (could be sub-block or full block)
                }

                spans[row].push(Span::styled(
                    character.to_string(),
                    Style::default().fg(color),
                ));
            }
        }

        // Add axis labels to the left side
        for row in 0..max_height {
            if spans.len() <= row {
                spans.push(Vec::new());
            }

            // Add axis label at appropriate positions
            let label = if row == max_label_pos {
                format!("{:>2} ", max_rps_f64 as u64)
            } else if row == power_of_2_pos && power_of_2_pos < max_height {
                format!("{:>2} ", power_of_2)
            } else if row == mid_value_pos
                && mid_value_pos < max_height
                && mid_value_pos != power_of_2_pos
            {
                format!("{:>2} ", mid_value)
            } else {
                "   ".to_string()
            };

            // Insert axis label at the beginning of each row
            spans[row].insert(0, Span::styled(label, Style::default().fg(Color::White)));
        }

        // Add time axis at bottom
        let mut time_axis = Vec::new();

        // Add spacing for Y-axis labels
        time_axis.push(Span::styled(
            "   ".to_string(),
            Style::default().fg(Color::White),
        ));

        for i in 0..graph_width {
            let seconds_ago = graph_width - 1 - i;
            let label = if seconds_ago == 0 {
                "0".to_string()
            } else if seconds_ago == 15 {
                "¼m".to_string()
            } else if seconds_ago == 30 {
                "½m".to_string()
            } else if seconds_ago == 45 {
                "¾m".to_string()
            } else if seconds_ago % 60 == 0 && seconds_ago > 0 {
                format!("{}m", seconds_ago / 60)
            } else {
                " ".to_string()
            };

            if label == " " {
                time_axis.push(Span::styled(" ".to_string(), Style::default()));
            } else {
                time_axis.push(Span::styled(label, Style::default().fg(Color::Gray)));
            }
        }

        // Add 1-second-ago count in bottom-right corner by overwriting last few positions
        if one_sec_ago_requests > Decimal::ZERO && graph_width >= 6 {
            let formatted_value: u32 = one_sec_ago_requests.try_into().unwrap_or(0);
            let one_sec_display = format!("1s:{}", formatted_value);
            let start_pos = graph_width - one_sec_display.len() + 1; // +1 to account for Y-axis spacing

            // Remove the last few spans to make room
            time_axis.truncate(start_pos + 1);

            // Add the 1-second-ago display with proper integer formatting
            time_axis.push(Span::styled(
                one_sec_display,
                Style::default().fg(Color::Cyan),
            ));
        }

        let mut lines: Vec<Line> = spans
            .into_iter()
            .map(|span_row| Line::from(span_row))
            .collect();

        // Add time axis as the last line
        lines.push(Line::from(time_axis));

        let graph_text = ratatui::text::Text::from(lines);

        drop(hist);

        let graph = Paragraph::new(graph_text)
            .block(
                Block::default()
                    .title(format!(
                        "Histogram (Requests: {} | Retries: {} | Errors: {}) - Green/Yellow/Red",
                        requests_total, retries_total, errors_total
                    ))
                    .borders(Borders::ALL),
            )
            .alignment(ratatui::layout::Alignment::Left);

        f.render_widget(graph, graph_area);
    }
}
