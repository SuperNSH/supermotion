use serde_json::{Value, json};
use unicode_segmentation::UnicodeSegmentation;
use vte::{Params, Parser, Perform};

use super::{Kit, code::column_of, files::read_text};

const MAX_COLS: usize = 300;
const MAX_ROWS: usize = 100;
const DEFAULT_IDLE_LIMIT: f64 = 2.0;
const LINE_DRAWING: &str = "┘┐┌└┼⎺⎻─⎼⎽├┤┴┬│≤≥π≠£·";

pub(super) fn run(name: &str, args: &Value, kit: &Kit) -> Option<Result<Value, String>> {
    (name == "cast-frames").then(|| {
        let (_, text) = read_text("TerminalReplay", args, kit, false)?;
        let number = |key: &str| args[key].as_f64().filter(|value| value.is_finite() && *value > 0.0);
        let fps = number("fps").ok_or("cast-frames needs a positive `fps`")?;
        let speed = number("speed").ok_or("cast-frames needs a positive `speed`")?;
        replay(&text, fps, speed, number("idleLimit"))
    })
}

fn replay(text: &str, fps: f64, speed: f64, idle_limit: Option<f64>) -> Result<Value, String> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().zip(1..);
    let header: Value = lines.next().and_then(|(line, _)| serde_json::from_str(line).ok()).unwrap_or_default();
    let version = header["version"].as_u64().unwrap_or_default();
    let (width, height) = match version {
        2 => (&header["width"], &header["height"]),
        3 => (&header["term"]["cols"], &header["term"]["rows"]),
        _ => (&Value::Null, &Value::Null),
    };
    let (Some(width), Some(height)) = (width.as_u64(), height.as_u64()) else {
        return Err("TerminalReplay: line 1 is not an asciicast v2 or v3 header".to_owned());
    };
    let (cols, rows) = size_of(width, height, 1)?;
    let idle_limit = idle_limit
        .or_else(|| header["idle_time_limit"].as_f64().filter(|limit| *limit > 0.0))
        .unwrap_or(DEFAULT_IDLE_LIMIT);

    let mut parser: Parser = Parser::new();
    let mut screen = Screen::new(cols, rows);
    let mut film = Film { steps: Vec::new(), shown: Vec::new(), cursor: Value::Null, cols, rows };
    let (mut recorded, mut played, mut frame) = (0.0_f64, 0.0_f64, 0_u64);
    for (line, number) in lines {
        if line.trim().is_empty() || (version == 3 && line.starts_with('#')) {
            continue;
        }
        let bad = || format!("TerminalReplay: line {number} is not an asciicast event");
        let (time, code, data): (f64, String, String) = serde_json::from_str(line).map_err(|_| bad())?;
        if time < 0.0 {
            return Err(bad());
        }
        let gap = if version == 3 { time } else { (time - recorded).max(0.0) };
        recorded = if version == 3 { recorded + time } else { recorded.max(time) };
        played += gap.min(idle_limit);
        let at = (played / speed * fps - 1e-6).ceil().max(0.0) as u64;
        match code.as_str() {
            "o" => {
                if at > frame {
                    film.take(frame, &mut screen);
                    frame = at;
                }
                parser.advance(&mut screen, data.as_bytes());
            }
            "r" => {
                let (width, height) = data
                    .split_once('x')
                    .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
                    .ok_or_else(bad)?;
                let (cols, rows) = size_of(width, height, number)?;
                if at > frame {
                    film.take(frame, &mut screen);
                    frame = at;
                }
                screen.resize(cols, rows);
                film.cols = film.cols.max(cols);
                film.rows = film.rows.max(rows);
            }
            _ => {}
        }
    }
    film.take(frame, &mut screen);
    Ok(json!({ "cols": film.cols, "rows": film.rows, "steps": film.steps }))
}

fn size_of(cols: u64, rows: u64, line: usize) -> Result<(usize, usize), String> {
    if cols == 0 || rows == 0 || cols > MAX_COLS as u64 || rows > MAX_ROWS as u64 {
        return Err(format!(
            "TerminalReplay: line {line} asks for {cols} columns by {rows} rows, the limit is {MAX_COLS} by {MAX_ROWS}"
        ));
    }
    Ok((cols as usize, rows as usize))
}

struct Film {
    steps: Vec<Value>,
    shown: Vec<Vec<Run>>,
    cursor: Value,
    cols: usize,
    rows: usize,
}

impl Film {
    fn take(&mut self, frame: u64, screen: &mut Screen) {
        let mut changed = Vec::new();
        self.shown.resize_with(screen.grid.len().max(self.shown.len()), Vec::new);
        for (index, shown) in self.shown.iter_mut().enumerate() {
            let runs = match screen.grid.get_mut(index) {
                Some(row) if !row.dirty => continue,
                Some(row) => {
                    row.dirty = false;
                    runs_of(&row.cells)
                }
                None => Vec::new(),
            };
            if *shown != runs {
                let wire = Value::Array(runs.iter().map(Run::wire).collect());
                *shown = runs;
                changed.push(json!([index, wire]));
            }
        }
        let cursor =
            if screen.cursor_visible { json!([screen.row, screen.col.min(screen.cols - 1)]) } else { Value::Null };
        if self.steps.is_empty() || !changed.is_empty() || cursor != self.cursor {
            self.cursor = cursor.clone();
            self.steps.push(json!([frame, cursor, changed]));
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Paint {
    #[default]
    Default,
    Index(u8),
    Rgb(u8, u8, u8),
    Foreground,
    Background,
}

impl Paint {
    fn indexed(index: u8) -> Self {
        let level = |step: u8| if step == 0 { 0 } else { 55 + 40 * step };
        match index {
            0..16 => Self::Index(index),
            16..232 => {
                let cube = index - 16;
                Self::Rgb(level(cube / 36), level(cube / 6 % 6), level(cube % 6))
            }
            _ => {
                let grey = 8 + 10 * (index - 232);
                Self::Rgb(grey, grey, grey)
            }
        }
    }

    fn wire(self) -> Value {
        match self {
            Self::Default => Value::Null,
            Self::Index(index) => json!(index),
            Self::Rgb(red, green, blue) => json!(format!("#{red:02x}{green:02x}{blue:02x}")),
            Self::Foreground => json!(-1),
            Self::Background => json!(-2),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Pen {
    fg: Paint,
    bg: Paint,
    reverse: bool,
}

impl Pen {
    fn colours(self) -> (Paint, Paint) {
        if !self.reverse {
            return (self.fg, self.bg);
        }
        let fg = if self.bg == Paint::Default { Paint::Background } else { self.bg };
        let bg = if self.fg == Paint::Default { Paint::Foreground } else { self.fg };
        (fg, bg)
    }
}

#[derive(Clone)]
struct Cell {
    text: String,
    pen: Pen,
}

impl Cell {
    fn blank(bg: Paint) -> Self {
        Self { text: " ".to_owned(), pen: Pen { bg, ..Pen::default() } }
    }

    fn is_tail(&self) -> bool {
        self.text.is_empty()
    }
}

#[derive(Clone)]
struct Row {
    cells: Vec<Cell>,
    dirty: bool,
}

impl Row {
    fn blank(cols: usize, bg: Paint) -> Self {
        Self { cells: vec![Cell::blank(bg); cols], dirty: true }
    }
}

#[derive(PartialEq)]
struct Run {
    start: usize,
    length: usize,
    text: String,
    fg: Paint,
    bg: Paint,
}

impl Run {
    fn wire(&self) -> Value {
        json!([self.start, self.length, self.text, self.fg.wire(), self.bg.wire()])
    }
}

fn runs_of(cells: &[Cell]) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut start = 0;
    while start < cells.len() {
        let colours = cells[start].pen.colours();
        let wide = |at: usize| cells.get(at + 1).is_some_and(Cell::is_tail);
        let alone = |at: usize| wide(at) || cells[at].text.chars().nth(1).is_some();
        let mut end = start + 1;
        if wide(start) {
            end += 1;
        } else if !alone(start) {
            while end < cells.len() && !alone(end) && cells[end].pen.colours() == colours {
                end += 1;
            }
        }
        let mut text: String = cells[start..end].iter().map(|cell| cell.text.as_str()).collect();
        let (fg, bg) = colours;
        let mut length = end - start;
        if bg == Paint::Default {
            let kept = text.trim_end_matches(' ').len();
            length -= text.len() - kept;
            text.truncate(kept);
        }
        if length > 0 {
            runs.push(Run { start, length, text, fg, bg });
        }
        start = end;
    }
    runs
}

#[derive(Clone, Copy, Default)]
struct Saved {
    row: usize,
    col: usize,
    pen: Pen,
}

struct Screen {
    cols: usize,
    grid: Vec<Row>,
    main: Option<Vec<Row>>,
    row: usize,
    col: usize,
    top: usize,
    bottom: usize,
    pen: Pen,
    saved: Saved,
    autowrap: bool,
    cursor_visible: bool,
    line_drawing: bool,
    last: Option<char>,
}

impl Screen {
    fn new(cols: usize, rows: usize) -> Self {
        Self {
            cols,
            grid: vec![Row::blank(cols, Paint::Default); rows],
            main: None,
            row: 0,
            col: 0,
            top: 0,
            bottom: rows - 1,
            pen: Pen::default(),
            saved: Saved::default(),
            autowrap: true,
            cursor_visible: true,
            line_drawing: false,
            last: None,
        }
    }

    fn resize(&mut self, cols: usize, rows: usize) {
        let dropped = (self.row + 1).saturating_sub(rows);
        for grid in std::iter::once(&mut self.grid).chain(self.main.as_mut()) {
            grid.drain(..dropped.min(grid.len()));
            grid.resize(rows, Row::blank(cols, Paint::Default));
            for row in grid {
                row.cells.resize(cols, Cell::blank(Paint::Default));
                row.dirty = true;
            }
        }
        self.cols = cols;
        self.row -= dropped;
        self.col = self.col.min(cols - 1);
        self.top = 0;
        self.bottom = rows - 1;
    }

    fn go(&mut self, row: usize, col: usize) {
        self.row = row.min(self.grid.len() - 1);
        self.col = col.min(self.cols - 1);
    }

    fn erase(&mut self, row: usize, from: usize, to: usize) {
        let blank = Cell::blank(self.pen.bg);
        let line = &mut self.grid[row];
        line.dirty = true;
        let (mut from, mut to) = (from.min(self.cols), to.min(self.cols));
        while from > 0 && from < self.cols && line.cells[from].is_tail() {
            from -= 1;
        }
        while to < self.cols && line.cells[to].is_tail() {
            to += 1;
        }
        line.cells[from..to.max(from)].fill(blank);
    }

    fn erase_rows(&mut self, from: usize, to: usize) {
        for row in from..to {
            self.erase(row, 0, self.cols);
        }
    }

    fn scroll(&mut self, top: usize, count: usize, up: bool) {
        let region = &mut self.grid[top..=self.bottom];
        let count = count.min(region.len());
        if up {
            region.rotate_left(count);
        } else {
            region.rotate_right(count);
        }
        let height = region.len();
        let blank = if up { height - count..height } else { 0..count };
        for (index, row) in region.iter_mut().enumerate() {
            row.dirty = true;
            if blank.contains(&index) {
                row.cells.fill(Cell::blank(self.pen.bg));
            }
        }
    }

    fn line_feed(&mut self) {
        if self.row == self.bottom {
            self.scroll(self.top, 1, true);
        } else {
            self.go(self.row + 1, self.col);
        }
    }

    fn reverse_line_feed(&mut self) {
        if self.row == self.top {
            self.scroll(self.top, 1, false);
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    fn join(&mut self, c: char) -> bool {
        let mut col = self.col.min(self.cols);
        let line = &mut self.grid[self.row];
        while col > 0 && line.cells[col - 1].is_tail() {
            col -= 1;
        }
        let Some(cell) = col.checked_sub(1).map(|at| &mut line.cells[at]) else {
            return push_if_joined(&mut " ".to_owned(), c);
        };
        let joined = push_if_joined(&mut cell.text, c);
        line.dirty |= joined;
        joined
    }

    fn put(&mut self, c: char) {
        if self.join(c) {
            return;
        }
        let width = column_of(c).min(self.cols);
        if self.col + width > self.cols {
            if self.autowrap {
                self.col = 0;
                self.line_feed();
            } else {
                self.col = self.cols - width;
            }
        }
        self.erase(self.row, self.col, self.col + width);
        let cells = &mut self.grid[self.row].cells;
        cells[self.col] = Cell { text: c.to_string(), pen: self.pen };
        if width == 2 {
            cells[self.col + 1] = Cell { text: String::new(), pen: self.pen };
        }
        self.col += width;
    }

    fn save(&mut self) {
        self.saved = Saved { row: self.row, col: self.col, pen: self.pen };
    }

    fn restore(&mut self) {
        let Saved { row, col, pen } = self.saved;
        self.go(row, col);
        self.pen = pen;
    }

    fn alternate(&mut self, on: bool) {
        if on && self.main.is_none() {
            let blank = vec![Row::blank(self.cols, Paint::Default); self.grid.len()];
            self.main = Some(std::mem::replace(&mut self.grid, blank));
        } else if !on && let Some(mut main) = self.main.take() {
            main.iter_mut().for_each(|row| row.dirty = true);
            self.grid = main;
        }
    }

    fn private_mode(&mut self, mode: u16, on: bool) {
        match mode {
            7 => self.autowrap = on,
            25 => self.cursor_visible = on,
            47 | 1047 => self.alternate(on),
            1048 if on => self.save(),
            1048 => self.restore(),
            1049 if on => {
                self.save();
                self.alternate(true);
            }
            1049 => {
                self.alternate(false);
                self.restore();
            }
            _ => {}
        }
    }

    fn select_graphics(&mut self, params: &Params) {
        let mut params = params.iter();
        while let Some(param) = params.next() {
            let code = param[0];
            let byte = |value: u16| u8::try_from(value).unwrap_or(u8::MAX);
            match code {
                0 => self.pen = Pen::default(),
                7 => self.pen.reverse = true,
                27 => self.pen.reverse = false,
                30..=37 => self.pen.fg = Paint::Index(byte(code - 30)),
                90..=97 => self.pen.fg = Paint::Index(byte(code - 82)),
                40..=47 => self.pen.bg = Paint::Index(byte(code - 40)),
                100..=107 => self.pen.bg = Paint::Index(byte(code - 92)),
                39 => self.pen.fg = Paint::Default,
                49 => self.pen.bg = Paint::Default,
                38 | 48 => {
                    let mut next = || params.next().map_or(0, |param| param[0]);
                    let paint = match param {
                        [_, 5, index, ..] => Some(Paint::indexed(byte(*index))),
                        [_, 2, .., red, green, blue] => Some(Paint::Rgb(byte(*red), byte(*green), byte(*blue))),
                        [_] => match next() {
                            5 => Some(Paint::indexed(byte(next()))),
                            2 => Some(Paint::Rgb(byte(next()), byte(next()), byte(next()))),
                            _ => None,
                        },
                        _ => None,
                    };
                    if let Some(paint) = paint {
                        if code == 38 {
                            self.pen.fg = paint;
                        } else {
                            self.pen.bg = paint;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn push_if_joined(cluster: &mut String, c: char) -> bool {
    if c.is_ascii() && cluster.is_ascii() || ('\u{1f1e6}'..='\u{1f1ff}').contains(&c) {
        return false;
    }
    cluster.push(c);
    let joined = matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}') || cluster.graphemes(true).nth(1).is_none();
    if !joined {
        cluster.pop();
    }
    joined
}

impl Perform for Screen {
    fn print(&mut self, c: char) {
        let drawn = match c {
            'j'..='~' if self.line_drawing => LINE_DRAWING.chars().nth(usize::from(c as u8 - b'j')).unwrap_or(c),
            _ => c,
        };
        self.last = Some(drawn);
        self.put(drawn);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | 0x0b | 0x0c => self.line_feed(),
            b'\r' => self.col = 0,
            0x08 => self.col = self.col.min(self.cols - 1).saturating_sub(1),
            b'\t' => self.go(self.row, (self.col / 8 + 1) * 8),
            _ => {}
        }
    }

    fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
        match (intermediates, byte) {
            ([b'('], _) => self.line_drawing = byte == b'0',
            ([], b'7') => self.save(),
            ([], b'8') => self.restore(),
            ([], b'D') => self.line_feed(),
            ([], b'M') => self.reverse_line_feed(),
            ([], b'E') => {
                self.col = 0;
                self.line_feed();
            }
            ([], b'c') => {
                let rows = self.grid.len();
                *self = Self::new(self.cols, rows);
            }
            _ => {}
        }
    }

    fn csi_dispatch(&mut self, params: &Params, intermediates: &[u8], ignore: bool, action: char) {
        let values: Vec<u16> = params.iter().map(|param| param[0]).collect();
        let raw = |index: usize| usize::from(values.get(index).copied().unwrap_or(0));
        let count = raw(0).max(1);
        match (intermediates, action) {
            _ if ignore => {}
            ([b'?'], 'h' | 'l') => values.iter().for_each(|&mode| self.private_mode(mode, action == 'h')),
            ([], 'm') => self.select_graphics(params),
            ([], 'A') => self.go(self.row.saturating_sub(count), self.col),
            ([], 'B' | 'e') => self.go(self.row + count, self.col),
            ([], 'C' | 'a') => self.go(self.row, self.col + count),
            ([], 'D') => self.go(self.row, self.col.min(self.cols - 1).saturating_sub(count)),
            ([], 'E') => self.go(self.row + count, 0),
            ([], 'F') => self.go(self.row.saturating_sub(count), 0),
            ([], 'G' | '`') => self.go(self.row, count - 1),
            ([], 'd') => self.go(count - 1, self.col),
            ([], 'H' | 'f') => self.go(count - 1, raw(1).max(1) - 1),
            ([], 'J') => match raw(0) {
                0 => {
                    self.erase(self.row, self.col, self.cols);
                    self.erase_rows(self.row + 1, self.grid.len());
                }
                1 => {
                    self.erase_rows(0, self.row);
                    self.erase(self.row, 0, self.col + 1);
                }
                2 => self.erase_rows(0, self.grid.len()),
                _ => {}
            },
            ([], 'K') => match raw(0) {
                0 => self.erase(self.row, self.col, self.cols),
                1 => self.erase(self.row, 0, self.col + 1),
                2 => self.erase(self.row, 0, self.cols),
                _ => {}
            },
            ([], 'X') => self.erase(self.row, self.col, self.col + count),
            ([], 'P' | '@') => {
                let blank = Cell::blank(self.pen.bg);
                let col = self.col.min(self.cols - 1);
                let line = &mut self.grid[self.row];
                let count = count.min(self.cols - col);
                if action == 'P' {
                    line.cells[col..].rotate_left(count);
                    line.cells[self.cols - count..].fill(blank);
                } else {
                    line.cells[col..].rotate_right(count);
                    line.cells[col..col + count].fill(blank);
                }
                line.dirty = true;
            }
            ([], 'L' | 'M') if (self.top..=self.bottom).contains(&self.row) => {
                self.scroll(self.row, count, action == 'M');
                self.col = 0;
            }
            ([], 'S') => self.scroll(self.top, count, true),
            ([], 'T') => self.scroll(self.top, count, false),
            ([], 'b') => {
                if let Some(c) = self.last {
                    for _ in 0..count.min(self.cols * self.grid.len()) {
                        self.put(c);
                    }
                }
            }
            ([], 'r') => {
                let top = count - 1;
                let bottom = if raw(1) == 0 { self.grid.len() } else { raw(1).min(self.grid.len()) } - 1;
                if top < bottom {
                    self.top = top;
                    self.bottom = bottom;
                    self.go(0, 0);
                }
            }
            ([], 's') => self.save(),
            ([], 'u') => self.restore(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::replay;

    fn cast(events: &[(f64, &str)]) -> String {
        let mut text = json!({ "version": 2, "width": 20, "height": 4 }).to_string();
        for (time, data) in events {
            text.push('\n');
            text.push_str(&json!([time, "o", data]).to_string());
        }
        text
    }

    fn answer(text: &str) -> Value {
        replay(text, 10.0, 1.0, None).expect("a recording")
    }

    fn screen(answer: &Value, frame: u64) -> Vec<String> {
        let mut rows = vec![String::new(); answer["rows"].as_u64().expect("rows") as usize];
        for step in answer["steps"].as_array().expect("steps") {
            if step[0].as_u64().expect("a frame") > frame {
                break;
            }
            for line in step[2].as_array().expect("lines") {
                let mut drawn = String::new();
                for run in line[1].as_array().expect("runs") {
                    let column = run[0].as_u64().expect("a column") as usize;
                    while drawn.chars().count() < column {
                        drawn.push(' ');
                    }
                    drawn.push_str(run[2].as_str().expect("text"));
                }
                rows[line[0].as_u64().expect("a row") as usize] = drawn;
            }
        }
        rows
    }

    fn lines(output: &str) -> Vec<String> {
        screen(&answer(&cast(&[(0.0, output)])), 0)
    }

    fn runs(output: &str) -> Value {
        answer(&cast(&[(0.0, output)]))["steps"][0][2][0][1].clone()
    }

    #[test]
    fn colour_codes_split_a_line_into_runs() {
        assert_eq!(
            runs("\u{1b}[31mred\u{1b}[0m \u{1b}[1;92mok\u{1b}[39;44m!\u{1b}[0m"),
            json!([[0, 3, "red", 1, null], [4, 2, "ok", 10, null], [6, 1, "!", null, 4]])
        );
        assert_eq!(
            runs("\u{1b}[38;5;196ma\u{1b}[38;2;1;2;3mb\u{1b}[38:2::4:5:6mc\u{1b}[48;5;244md\u{1b}[0;7me"),
            json!([
                [0, 1, "a", "#ff0000", null],
                [1, 1, "b", "#010203", null],
                [2, 1, "c", "#040506", null],
                [3, 1, "d", "#040506", "#808080"],
                [4, 1, "e", -2, -1]
            ])
        );
    }

    #[test]
    fn a_carriage_return_redraws_a_progress_bar_in_place() {
        let text = cast(&[(0.0, "[#   ] 25%"), (1.0, "\r[####] 100%\r\n"), (1.5, "done")]);
        let answer = answer(&text);
        assert_eq!(screen(&answer, 0)[0], "[#   ] 25%");
        assert_eq!(screen(&answer, 9)[0], "[#   ] 25%");
        assert_eq!(screen(&answer, 10), ["[####] 100%", "", "", ""]);
        assert_eq!(screen(&answer, 15)[1], "done");
        assert_eq!(answer["steps"][2][2], json!([[1, [[0, 4, "done", null, null]]]]), "only the changed line");
        assert_eq!(answer["steps"][2][1], json!([1, 4]));
    }

    #[test]
    fn clearing_scrolling_and_moving_the_cursor() {
        assert_eq!(lines("old\r\ntext\u{1b}[2J\u{1b}[Hnew"), ["new", "", "", ""]);
        assert_eq!(lines("1\r\n2\r\n3\r\n4\r\n5"), ["2", "3", "4", "5"]);
        assert_eq!(lines("abcdef\u{1b}[3D\u{1b}[K\u{1b}[2;5Hx"), ["abc", "    x", "", ""]);
        assert_eq!(lines("a\r\nb\r\nc\r\nd\u{1b}[2;3r\u{1b}[3;1H\nz"), ["a", "c", "z", "d"]);
        assert_eq!(lines("\u{1b}]0;title\u{7}\u{1b}[>4;2m\u{1b}[5ih\ti"), ["h       i", "", "", ""]);
        assert_eq!(lines("\u{1b}(0lqk\u{1b}(Bq"), ["┌─┐q", "", "", ""]);
    }

    #[test]
    fn the_alternate_screen_gives_the_main_screen_back() {
        let answer = answer(&cast(&[
            (0.0, "$ top"),
            (1.0, "\u{1b}[?1049h\u{1b}[?25l\u{1b}[Hfull screen"),
            (2.0, "\u{1b}[?1049l\u{1b}[?25h"),
        ]));
        assert_eq!(screen(&answer, 10)[0], "full screen");
        assert_eq!(answer["steps"][1][1], json!(null), "a hidden cursor");
        assert_eq!(screen(&answer, 20)[0], "$ top");
        assert_eq!(answer["steps"][2][1], json!([0, 5]));
    }

    #[test]
    fn wide_and_combining_characters_take_their_cells() {
        assert_eq!(
            runs("a漢e\u{301}👍\u{1f3fd}b"),
            json!([
                [0, 1, "a", null, null],
                [1, 2, "漢", null, null],
                [3, 1, "e\u{301}", null, null],
                [4, 2, "👍\u{1f3fd}", null, null],
                [6, 1, "b", null, null]
            ])
        );
        assert_eq!(
            runs("\u{26a0}\u{fe0f} x"),
            json!([[0, 1, "\u{26a0}\u{fe0f}", null, null], [1, 2, " x", null, null]])
        );
        assert_eq!(lines("1234567890123456789漢")[..2], ["1234567890123456789", "漢"]);
    }

    #[test]
    fn marks_of_other_scripts_stay_in_the_cell_they_mark() {
        assert_eq!(runs("กีกี|"), json!([[0, 1, "กี", null, null], [1, 1, "กี", null, null], [2, 1, "|", null, null]]));
        assert_eq!(
            runs("\u{5e9}\u{5c1}\u{5b8}\u{628}\u{64e}\u{915}\u{93e}\u{e19}\u{e33}|"),
            json!([
                [0, 1, "\u{5e9}\u{5c1}\u{5b8}", null, null],
                [1, 1, "\u{628}\u{64e}", null, null],
                [2, 1, "\u{915}\u{93e}", null, null],
                [3, 1, "\u{e19}\u{e33}", null, null],
                [4, 1, "|", null, null]
            ])
        );
        assert_eq!(answer(&cast(&[(0.0, "กีกี")]))["steps"][0][1], json!([0, 2]), "the cursor");
        assert_eq!(runs("🇹🇭|"), json!([[0, 3, "🇹🇭|", null, null]]), "a flag keeps two cells");
        assert_eq!(lines("\u{e35}\u{200b}a\u{200e}b")[0], "a\u{200e}b");
    }

    #[test]
    fn long_pauses_are_shortened_and_speed_applies_after() {
        let text = cast(&[(0.0, "a"), (10.0, "b"), (10.5, "c")]);
        let frames = |speed, idle| -> Vec<u64> {
            let answer = replay(&text, 10.0, speed, idle).expect("a recording");
            answer["steps"].as_array().expect("steps").iter().map(|step| step[0].as_u64().expect("frame")).collect()
        };
        assert_eq!(frames(1.0, None), [0, 20, 25], "two seconds by default");
        assert_eq!(frames(1.0, Some(4.0)), [0, 40, 45]);
        assert_eq!(frames(2.0, Some(4.0)), [0, 20, 23]);
        let with_header = text.replacen("\"height\":4", "\"height\":4,\"idle_time_limit\":1", 1);
        let answer = replay(&with_header, 10.0, 1.0, None).expect("a recording");
        assert_eq!(answer["steps"][1][0], 10, "the recording's own limit");
    }

    #[test]
    fn version_3_counts_from_the_event_before_and_takes_comments_and_resizes() {
        let text = concat!(
            "{\"version\":3,\"term\":{\"cols\":10,\"rows\":2}}\n",
            "# a comment\n",
            "[0.5,\"o\",\"a\"]\n",
            "\n",
            "[0.5,\"r\",\"30x3\"]\n",
            "[0.5,\"o\",\"b\"]\n",
            "[0.0,\"x\",\"0\"]\n",
        );
        let answer = answer(text);
        assert_eq!((answer["cols"].as_u64(), answer["rows"].as_u64()), (Some(30), Some(3)));
        assert_eq!(screen(&answer, 4)[0], "");
        assert_eq!(screen(&answer, 5)[0], "a");
        assert_eq!(screen(&answer, 15)[0], "ab");
    }

    #[test]
    fn a_bad_recording_names_the_line() {
        let error = |text: &str| replay(text, 30.0, 1.0, None).expect_err("a bad recording");
        let head = cast(&[]);
        assert_eq!(error("hello"), "TerminalReplay: line 1 is not an asciicast v2 or v3 header");
        assert_eq!(error("{\"version\":1}"), "TerminalReplay: line 1 is not an asciicast v2 or v3 header");
        assert_eq!(
            error(&format!("{head}\n[0,\"o\",\"a\"]\nnope")),
            "TerminalReplay: line 3 is not an asciicast event"
        );
        assert_eq!(error(&format!("{head}\n[-1,\"o\",\"a\"]")), "TerminalReplay: line 2 is not an asciicast event");
        assert_eq!(
            error("{\"version\":2,\"width\":301,\"height\":24}"),
            "TerminalReplay: line 1 asks for 301 columns by 24 rows, the limit is 300 by 100"
        );
    }

    #[test]
    fn the_same_recording_gives_the_same_answer_twice() {
        let text = cast(&[(0.0, "\u{1b}[32ma\r\n"), (0.3, "b")]);
        assert_eq!(answer(&text).to_string(), answer(&text).to_string());
    }
}
