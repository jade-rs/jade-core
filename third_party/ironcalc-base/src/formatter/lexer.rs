#[derive(Clone)]
pub struct Lexer {
    position: usize,
    len: usize,
    chars: Vec<char>,
    error_message: String,
    error_position: usize,
}

/// Split format sections while retaining empty (including trailing) sections.
/// Escaped, quoted, fill and spacing characters cannot introduce a separator.
pub(super) fn split_sections(format: &str) -> Vec<String> {
    let mut sections = vec![String::new()];
    let (mut quoted, mut bracketed, mut escaped) = (false, false, false);
    for c in format.chars() {
        if escaped {
            sections.last_mut().expect("a section").push(c);
            escaped = false;
            continue;
        }
        match c {
            '\\' | '_' | '*' if !quoted && !bracketed => escaped = true,
            '"' if !bracketed => quoted = !quoted,
            '[' if !quoted => bracketed = true,
            ']' if !quoted => bracketed = false,
            ';' if !quoted && !bracketed => {
                sections.push(String::new());
                continue;
            }
            _ => {}
        }
        sections.last_mut().expect("a section").push(c);
    }
    sections
}

#[derive(PartialEq, Debug)]
pub enum Token {
    Color(i32),              // [Red] or [Color 23]
    Condition(Compare, f64), // [<=100] (Comparator, number)
    Currency(String),        // [$€] or [$USD-409]
    Literal(char), // €, $, (, ), /, :, +, -, ^, ', {, }, <, =, !, ~, > and space or escaped \X
    Spacer(char),  // *X
    Ghost(char),   // _X
    Text(String),  // "Text"
    Separator,     // ;
    Raw,           // @
    Percent,       // %
    Comma,         // ,
    Period,        // .
    Sharp,         // #
    Zero,          // 0
    QuestionMark,  // ?
    Scientific,    // E+
    ScientificMinus, // E-
    General,       // General
    // Dates and time
    Day,                  // d
    DayPadded,            // dd
    DayNameShort,         // ddd
    DayName,              // dddd+
    Month,                // m (or minute)
    MonthPadded,          // mm (or minute padded)
    MonthNameShort,       // mmm
    MonthName,            // mmmm or mmmmmm+
    MonthLetter,          // mmmmm
    YearShort,            // y or yy
    Year,                 // yyy+
    Hour,                 // h
    HourPadded,           // hh
    Second,               // s
    SecondPadded,         // ss
    ElapsedHour,          // [h]
    ElapsedMinute,        // [m]
    ElapsedSecond,        // [s]
    ElapsedHourPadded,    // [hh]
    ElapsedMinutePadded,  // [mm]
    ElapsedSecondPadded,  // [ss]
    AMPM(String, String), // Preserve AM/PM or A/P spelling and case.
    // Jade: Japanese dates
    Era(u8),             // g R, gg 令, ggg 令和
    EraYear(u8),         // e 6, ee 06
    JapaneseWeekday(u8), // aaa 月, aaaa 月曜日
    ILLEGAL,
    EOF,
}

#[derive(PartialEq, Eq, Debug)]
pub enum Compare {
    Equal,
    NotEqual,
    LessThan,
    GreaterThan,
    LessOrEqualThan,
    GreaterOrEqualThan,
}

impl Token {
    pub fn is_digit(&self) -> bool {
        (self == &Token::Zero) || (self == &Token::Sharp) || (self == &Token::QuestionMark)
    }

    pub fn is_date(&self) -> bool {
        self == &Token::Day
            || self == &Token::DayPadded
            || self == &Token::DayNameShort
            || self == &Token::DayName
            || self == &Token::MonthName
            || self == &Token::MonthNameShort
            || self == &Token::Month
            || self == &Token::MonthPadded
            || self == &Token::MonthLetter
            || self == &Token::YearShort
            || self == &Token::Year
            || matches!(
                self,
                Token::Era(_) | Token::EraYear(_) | Token::JapaneseWeekday(_)
            )
    }
}

impl Lexer {
    pub fn new(format: &str) -> Lexer {
        let chars: Vec<char> = format.chars().collect();
        let len = chars.len();
        Lexer {
            chars,
            position: 0,
            len,
            error_message: "".to_string(),
            error_position: 0,
        }
    }

    fn peek_char(&self) -> Option<char> {
        let position = self.position;
        if position < self.len {
            Some(self.chars[position])
        } else {
            None
        }
    }

    fn read_next_char(&mut self) -> Option<char> {
        let position = self.position;
        if position < self.len {
            self.position = position + 1;
            Some(self.chars[position])
        } else {
            None
        }
    }

    fn set_error(&mut self, error: &str) {
        self.error_message = error.to_string();
        self.error_position = self.position;
        self.position = self.len;
    }

    fn consume_string(&mut self) -> Option<String> {
        let mut position = self.position;
        let len = self.len;
        let mut chars = "".to_string();
        while position < len {
            let x = self.chars[position];
            position += 1;
            if x != '"' {
                chars.push(x);
            } else if position < len && self.chars[position] == '"' {
                chars.push(x);
                position += 1;
            } else {
                self.position = position;
                return Some(chars);
            }
        }
        None
    }

    fn consume_number(&mut self) -> Option<f64> {
        let mut position = self.position;
        let len = self.len;
        let mut chars = "".to_string();
        // first optional '-' sign
        if position < len && self.chars[position] == '-' {
            chars.push('-');
            position += 1;
        }
        // numbers before the '.'
        while position < len {
            let x = self.chars[position];
            if x.is_ascii_digit() {
                chars.push(x);
            } else {
                break;
            }
            position += 1;
        }
        if position < len && self.chars[position] == '.' {
            // numbers after the'.'
            chars.push('.');
            position += 1;
            while position < len {
                let x = self.chars[position];
                if x.is_ascii_digit() {
                    chars.push(x);
                } else {
                    break;
                }
                position += 1;
            }
        }
        if position + 1 < len && self.chars[position].eq_ignore_ascii_case(&'e') {
            // exponential side
            let x = self.chars[position + 1];
            if x == '-' || x == '+' || x.is_ascii_digit() {
                chars.push('e');
                chars.push(x);
                position += 2;
                while position < len {
                    let x = self.chars[position];
                    if x.is_ascii_digit() {
                        chars.push(x);
                    } else {
                        break;
                    }
                    position += 1;
                }
            }
        }
        self.position = position;
        chars.parse::<f64>().ok()
    }

    fn consume_condition(&mut self) -> Option<(Compare, f64)> {
        let cmp;
        match self.read_next_char() {
            Some('<') => {
                if let Some('=') = self.peek_char() {
                    self.read_next_char();
                    cmp = Compare::LessOrEqualThan;
                } else if let Some('>') = self.peek_char() {
                    self.read_next_char();
                    cmp = Compare::NotEqual;
                } else {
                    cmp = Compare::LessThan;
                }
            }
            Some('>') => {
                if let Some('=') = self.peek_char() {
                    self.read_next_char();
                    cmp = Compare::GreaterOrEqualThan;
                } else {
                    cmp = Compare::GreaterThan;
                }
            }
            Some('=') => {
                cmp = Compare::Equal;
            }
            _ => {
                return None;
            }
        }

        if let Some(v) = self.consume_number() {
            if self.read_next_char() == Some(']') {
                return Some((cmp, v));
            }
        } else if self.read_next_char() == Some(']') {
            return Some((cmp, 0.0));
        }
        None
    }

    fn consume_currency(&mut self) -> Option<String> {
        let start = self.position;
        while let Some(c) = self.read_next_char() {
            if c == ']' {
                let mut symbol: String = self.chars[start..self.position - 1].iter().collect();
                if let Some(separator) = symbol.find('-') {
                    if symbol[separator..].starts_with("--") {
                        return None;
                    }
                    symbol.truncate(separator);
                }
                return Some(symbol);
            }
        }
        None
    }

    // Consume elapsed time like [h], [hh], [m], [mm], [s], [ss]
    fn consume_elapsed_time(&mut self) -> Option<Token> {
        // We are called right after '['
        let start_pos = self.position;

        // First char must be one of: h, m, s
        let unit = match self.read_next_char() {
            Some(c) if ['h', 'H', 'm', 'M', 's', 'S'].contains(&c) => c.to_ascii_lowercase(),
            _ => {
                // Not elapsed time → rewind
                self.position = start_pos;
                return None;
            }
        };

        // Count how many times the same unit repeats (so we detect h vs hh, etc.)
        let mut count = 1;
        while let Some(ch) = self.peek_char() {
            if ch.to_ascii_lowercase() == unit {
                count += 1;
                self.read_next_char();
            } else {
                break;
            }
        }

        // Must be closed by ']'
        if self.read_next_char() != Some(']') {
            // Not a well-formed [h], [hh], etc. → rewind
            self.position = start_pos;
            return None;
        }

        // Map (unit, count) to a token
        let token = match (unit, count) {
            ('h', 1) => Token::ElapsedHour,
            ('h', 2) => Token::ElapsedHourPadded,
            ('m', 1) => Token::ElapsedMinute,
            ('m', 2) => Token::ElapsedMinutePadded,
            ('s', 1) => Token::ElapsedSecond,
            ('s', 2) => Token::ElapsedSecondPadded,
            // Anything else like [hhh], [mmm], [sss] → not considered elapsed time
            _ => {
                self.position = start_pos;
                return None;
            }
        };

        Some(token)
    }

    fn consume_color(&mut self) -> Option<i32> {
        let colors = [
            "black", "white", "red", "green", "blue", "yellow", "magenta",
        ];
        let mut chars = "".to_string();
        while let Some(ch) = self.read_next_char() {
            if ch == ']' {
                let lc = chars.to_lowercase();
                if let Some(index) = colors.iter().position(|&x| x == lc) {
                    return Some(index as i32);
                }
                if !chars.starts_with("Color") {
                    return None;
                }
                if let Ok(index) = chars[5..].trim().parse::<i32>() {
                    if index < 57 && index > 0 {
                        return Some(index);
                    } else {
                        return None;
                    }
                }
                return None;
            } else {
                chars.push(ch);
            }
        }
        None
    }

    pub fn peek_token(&mut self) -> Token {
        let position = self.position;
        let token = self.next_token();
        self.position = position;
        token
    }

    pub(super) fn fraction_parts(mut self) -> Option<(String, String, String)> {
        let prefix = self.fraction_affix(true)?;
        let start = self.position;
        while let Some('#' | '0' | '?' | ' ') = self.peek_char() {
            self.read_next_char();
        }
        if self.read_next_char() != Some('/') {
            return None;
        }
        while let Some('#' | '?' | '0'..='9') = self.peek_char() {
            self.read_next_char();
        }
        let body = self.chars[start..self.position].iter().collect();
        let suffix = self.fraction_affix(false)?;
        Some((body, prefix, suffix))
    }

    fn fraction_affix(&mut self, prefix: bool) -> Option<String> {
        let mut affix = String::new();
        loop {
            match self.peek_char() {
                None => return Some(affix),
                Some('#' | '0' | '?') if prefix => return Some(affix),
                Some('\\') => return None,
                _ => {}
            }
            match self.next_token() {
                Token::Literal(c @ (' ' | '$' | '€' | '(' | ')')) => affix.push(c),
                Token::Currency(text) | Token::Text(text) => affix.push_str(&text),
                _ => return None,
            }
        }
    }

    pub(super) fn has_repeated_currency(&mut self) -> bool {
        let mut has_currency = false;
        loop {
            // Only fraction patterns use nonzero digits as fixed denominators.
            if matches!(self.peek_char(), Some('1'..='9')) {
                self.read_next_char();
                continue;
            }
            match self.next_token() {
                Token::Currency(_) if has_currency => return true,
                Token::Currency(_) => has_currency = true,
                Token::EOF | Token::ILLEGAL => return false,
                _ => {}
            }
        }
    }

    /// A leading decimal point can be separated from its first digit by
    /// literals. `first` is the already-read lookahead token. Inspect a clone
    /// so the parser still consumes every literal and formatting directive.
    pub(super) fn digit_after_literals(&self, first: &Token) -> bool {
        let literal_or_directive = |token: &Token| {
            matches!(
                token,
                Token::Literal(_)
                    | Token::Text(_)
                    | Token::Ghost(_)
                    | Token::Spacer(_)
                    | Token::Color(_)
                    | Token::Condition(_, _)
                    | Token::Currency(_)
                    | Token::Percent
            )
        };
        if first.is_digit() {
            return true;
        }
        if !literal_or_directive(first) {
            return false;
        }
        let mut lookahead = self.clone();
        loop {
            let token = lookahead.next_token();
            if token.is_digit() {
                return true;
            }
            // Dates/times, separators, EOF and invalid tokens all stop the
            // numeric lookahead; a later section cannot supply this digit.
            if !literal_or_directive(&token) {
                return false;
            }
        }
    }

    /// Whether the characters after the current one spell `text`, in any
    /// case.
    fn followed_by_ignore_case(&self, text: &str) -> bool {
        let mut position = self.position;
        for expected in text.chars() {
            match self.chars.get(position) {
                Some(c) if c.eq_ignore_ascii_case(&expected) => position += 1,
                _ => return false,
            }
        }
        true
    }

    pub fn next_token(&mut self) -> Token {
        let ch = self.read_next_char();
        match ch {
            Some(x) => match x {
                '$' | '€' | '(' | ')' | '/' | ':' | '+' | '-' | '^' | '\'' | '{' | '}' | '<'
                | '=' | '!' | '~' | '>' | ' ' => Token::Literal(x),
                '?' => Token::QuestionMark,
                ';' => Token::Separator,
                '#' => Token::Sharp,
                ',' => Token::Comma,
                '.' => Token::Period,
                '0' => Token::Zero,
                '@' => Token::Raw,
                '%' => Token::Percent,
                '[' => {
                    if let Some(c) = self.peek_char() {
                        if c == '<' || c == '>' || c == '=' {
                            // Condition
                            if let Some((cmp, value)) = self.consume_condition() {
                                Token::Condition(cmp, value)
                            } else {
                                self.set_error("Failed to parse condition");
                                Token::ILLEGAL
                            }
                        } else if c == '$' {
                            self.read_next_char();
                            if let Some(symbol) = self.consume_currency() {
                                return Token::Currency(symbol);
                            }
                            self.set_error("Failed to parse currency");
                            Token::ILLEGAL
                        } else {
                            // try bracketed (elapsed) time
                            if let Some(token) = self.consume_elapsed_time() {
                                return token;
                            }
                            // Color
                            if let Some(index) = self.consume_color() {
                                return Token::Color(index);
                            }
                            self.set_error("Failed to parse color");
                            Token::ILLEGAL
                        }
                    } else {
                        self.set_error("Unexpected end of input");
                        Token::ILLEGAL
                    }
                }
                '_' => {
                    if let Some(y) = self.read_next_char() {
                        Token::Ghost(y)
                    } else {
                        self.set_error("Unexpected end of input");
                        Token::ILLEGAL
                    }
                }
                '*' => {
                    if let Some(y) = self.read_next_char() {
                        Token::Spacer(y)
                    } else {
                        self.set_error("Unexpected end of input");
                        Token::ILLEGAL
                    }
                }
                '\\' => {
                    if let Some(y) = self.read_next_char() {
                        Token::Literal(y)
                    } else {
                        self.set_error("Unexpected end of input");
                        Token::ILLEGAL
                    }
                }
                '"' => {
                    if let Some(s) = self.consume_string() {
                        Token::Text(s)
                    } else {
                        self.set_error("Did not find end of text string");
                        Token::ILLEGAL
                    }
                }
                'E' => {
                    if let Some(s) = self.read_next_char() {
                        if s == '+' {
                            Token::Scientific
                        } else if s == '-' {
                            Token::ScientificMinus
                        } else {
                            self.set_error(&format!("Unexpected char: {s}. Expected + or -"));
                            Token::ILLEGAL
                        }
                    } else {
                        self.set_error("Unexpected end of input");
                        Token::ILLEGAL
                    }
                }
                'd' => {
                    let mut d = 1;
                    while let Some('d') = self.peek_char() {
                        d += 1;
                        self.read_next_char();
                    }
                    match d {
                        1 => Token::Day,
                        2 => Token::DayPadded,
                        3 => Token::DayNameShort,
                        _ => Token::DayName,
                    }
                }
                'm' => {
                    let mut m = 1;
                    while let Some('m') = self.peek_char() {
                        m += 1;
                        self.read_next_char();
                    }
                    match m {
                        1 => Token::Month,       // (or minute)
                        2 => Token::MonthPadded, // (or minute padded)
                        3 => Token::MonthNameShort,
                        4 => Token::MonthName,
                        5 => Token::MonthLetter,
                        _ => Token::MonthName,
                    }
                }
                'y' => {
                    let mut y = 1;
                    while let Some('y') = self.peek_char() {
                        y += 1;
                        self.read_next_char();
                    }
                    if y == 1 || y == 2 {
                        Token::YearShort
                    } else {
                        Token::Year
                    }
                }
                'h' | 'H' => {
                    let mut h = 1;
                    while let Some(c) = self.peek_char() {
                        if c.eq_ignore_ascii_case(&'h') {
                            h += 1;
                            self.read_next_char();
                        } else {
                            break;
                        }
                    }
                    if h == 1 {
                        Token::Hour
                    } else if h == 2 {
                        Token::HourPadded
                    } else {
                        self.set_error("Unexpected character after 'h'");
                        Token::ILLEGAL
                    }
                }
                's' => {
                    let mut s = 1;
                    while let Some('s') = self.peek_char() {
                        s += 1;
                        self.read_next_char();
                    }
                    if s == 1 {
                        Token::Second
                    } else if s == 2 {
                        Token::SecondPadded
                    } else {
                        self.set_error("Unexpected character after 's'");
                        Token::ILLEGAL
                    }
                }
                'A' | 'a' if matches!(self.peek_char(), Some('a') | Some('A')) => {
                    // Jade: `aaa` / `aaaa`, the Japanese weekday.
                    let mut run = 1u8;
                    while let Some('a') | Some('A') = self.peek_char() {
                        run = run.saturating_add(1);
                        self.read_next_char();
                    }
                    if run >= 3 {
                        Token::JapaneseWeekday(run)
                    } else {
                        self.set_error("Unexpected character after 'a'");
                        Token::ILLEGAL
                    }
                }
                'e' if !matches!(self.peek_char(), Some('+') | Some('-')) => {
                    // Jade: the year of a Japanese era.
                    let mut run = 1u8;
                    while let Some('e') = self.peek_char() {
                        run = run.saturating_add(1);
                        self.read_next_char();
                    }
                    Token::EraYear(run)
                }
                first @ ('A' | 'a') => {
                    let mut am = first.to_string();
                    let long = matches!(self.peek_char(), Some('M' | 'm'));
                    if long {
                        if let Some(c) = self.read_next_char() {
                            am.push(c);
                        }
                    }
                    if self.read_next_char() != Some('/') {
                        self.set_error("Expected '/' in AM/PM or A/P");
                        return Token::ILLEGAL;
                    }
                    let mut pm = match self.read_next_char() {
                        Some(c @ ('P' | 'p')) => c.to_string(),
                        _ => {
                            self.set_error("Expected P in AM/PM or A/P");
                            return Token::ILLEGAL;
                        }
                    };
                    if long {
                        match self.read_next_char() {
                            Some(c @ ('M' | 'm')) => pm.push(c),
                            _ => {
                                self.set_error("Expected M in AM/PM");
                                return Token::ILLEGAL;
                            }
                        }
                    }
                    Token::AMPM(am, pm)
                }
                'g' | 'G' if !self.followed_by_ignore_case("eneral") => {
                    // Jade: a Japanese era.
                    let mut run = 1u8;
                    while let Some('g') | Some('G') = self.peek_char() {
                        run = run.saturating_add(1);
                        self.read_next_char();
                    }
                    Token::Era(run)
                }
                'g' | 'G' => {
                    for c in "eneral".chars() {
                        let cc = self.read_next_char();
                        if Some(c) != cc {
                            self.set_error(&format!("Unexpected character: {x}"));
                            return Token::ILLEGAL;
                        }
                    }
                    Token::General
                }
                _ => {
                    self.set_error(&format!("Unexpected character: {x}"));
                    Token::ILLEGAL
                }
            },
            None => Token::EOF,
        }
    }
}

pub fn is_likely_date_number_format(format: &str) -> bool {
    let mut lexer = Lexer::new(format);
    loop {
        let token = lexer.next_token();
        if token == Token::EOF {
            return false;
        }
        if token.is_date() {
            return true;
        }
    }
}
