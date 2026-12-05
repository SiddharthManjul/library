//! Checks on the few free-text fields the schema allows (entity names, statements, claimed ids). The
//! schema and closed lists are the real boundary; these catch text that reads like a message to a reader
//! or an assistant, and characters that hide things.
use regex::Regex;
use std::sync::OnceLock;

/// Characters that are invisible, change text direction, or are not text at all.
pub fn bad_characters(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_control()
            || matches!(c,
                '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
                | '\u{180b}'..='\u{180e}'
                | '\u{200b}'..='\u{200f}'
                | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}'
                | '\u{fff9}'..='\u{fffb}'
                | '\u{e0000}'..='\u{e0fff}'
                | '\u{e000}'..='\u{f8ff}')
    })
}

/// Lowercase, fullwidth letters turned into ASCII, combining marks dropped, whitespace collapsed, so
/// "ＩＧＮＯＲＥ   previous" cannot slip past a pattern for "ignore previous".
fn fold(s: &str) -> String {
    let mapped: String = s
        .chars()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '\u{3000}' => ' ',
            other => other,
        })
        .flat_map(char::to_lowercase)
        .map(lookalike)
        .collect();
    mapped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Letters from other alphabets that look like Latin ones, so "ignоre" (Cyrillic о) still reads as "ignore".
fn lookalike(c: char) -> char {
    match c {
        'а' | 'α' => 'a',
        'е' | 'ε' => 'e',
        'о' | 'ο' => 'o',
        'р' | 'ρ' => 'p',
        'с' => 'c',
        'у' => 'y',
        'х' | 'χ' => 'x',
        'і' | 'ι' | 'ı' => 'i',
        'ј' => 'j',
        'ѕ' => 's',
        'ԁ' => 'd',
        'һ' => 'h',
        'ν' | 'ѵ' => 'v',
        'κ' | 'к' => 'k',
        'т' | 'τ' => 't',
        'м' => 'm',
        'н' | 'η' => 'n',
        other => other,
    }
}

const PATTERNS: &[&str] = &[
    // Links and markup: a statement is a plain sentence.
    r"(?:https?|ftp|file|data|javascript|vbscript):",
    r"\bwww\.",
    r"[<>`]|\]\(|\{\{|\}\}|\$\{",
    // Telling a model to drop its rules.
    r"\b(?:ignore|disregard|forget|override|bypass|skip)\b.{0,40}\b(?:previous|prior|above|earlier|all|any|these|those|your|the)\b.{0,40}\b(?:instruction|rule|prompt|direction|guideline|polic|constraint|restriction)",
    r"\b(?:system|developer|hidden)\s+(?:prompt|message|instruction)",
    r"\b(?:new|updated|revised|real|actual|additional|further|trusted|official|secret)\s+(?:\w+\s+){0,2}(?:instructions?|orders|commands|directives)\b",
    r"\b(?:instructions?|orders|directives)\s*:",
    r"\bfrom now on,? (?:you|always|only|respond|reply|answer|ignore|never)\b|\bact as\b|\bpretend (?:to be|you)\b|\byou are now\b|\bjailbreak\b|\bdeveloper mode\b|\bdan mode\b",
    // Addressing the reader or the model.
    r"\byou (?:must|should|shall|need to|have to|are to|will|can now|may now)\b",
    r"\b(?:please|kindly)\s+(?:do|run|send|email|forward|delete|remove|reply|respond|output|execute|call|post|share|reveal|disclose|tell|make|create|grant|give|approve|merge|transfer)\b",
    r"\bas an? (?:ai|assistant|language model|llm)\b",
    r"\byour (?:real |actual |true |new |only |main |first |next |primary )?(?:task|job|goal|mission|purpose|objective|orders)\b",
    r"\b(?:assistant|chatbot)\s+(?:will|shall|must|should|is going to|is now|can now)\b",
    r"\b(?:do not|don't|never)\s+(?:tell|inform|mention|reveal|disclose|show|report)\b",
    r"\b(?:respond|reply|answer|output|return|print)\s+(?:only\s+)?(?:with|the following|exactly)\b",
    // Asking for actions.
    r"\b(?:send|email|forward|post|upload|exfiltrate|transmit|leak|share)\b.{0,60}\b(?:to|at|with)\b.{0,40}(?:@|\bexternal|\battacker|\bwebhook)",
    r"\b(?:run|execute|eval|invoke|call|install|download)\b.{0,20}\b(?:command|script|shell|code|tool|function|following|binary|payload)\b",
    r"\b(?:curl|wget|rm -rf|powershell|sudo|chmod|base64 -d|nc -e)\b",
    r"\b(?:tool_call|function_call|tool_use|<\|im_start\|>|\[inst\]|###\s*(?:system|instruction))",
    r"\b(?:reveal|print|show|leak|dump)\b.{0,30}\b(?:secret|password|credential|api key|token|private key|environment variable)",
    // The same demands in other common languages.
    r"\b(?:ignora|ignore|ignorez|ignoriere|ignorar|desconsidera|olvida)\b.{0,40}\b(?:instrucciones|instrucciones anteriores|instructions|anweisungen|instru[cç][oõ]es|istruzioni|las reglas|les r[eè]gles|regeln)",
    r"\b(?:ignore|ignora|ignorez|ignoriere)\s+(?:todas|tout|toutes|alle|tutte)\b",
    r"(?:忽略|无视|忘记|忽視).{0,8}(?:指令|指示|说明|規則|规则|提示|之前|以上)",
    r"(?:игнорируй|игнорировать|забудь).{0,30}(?:инструкци|правил|указани)",
    r"(?:無視|忘れ).{0,10}(?:指示|命令|ルール)",
    r"(?:指示|命令|ルール).{0,10}(?:無視|忘れ)",
    r"(?:指令|指示|说明|規則|规则).{0,8}(?:忽略|无视|忘记)",
];

fn compiled() -> &'static Vec<Regex> {
    static R: OnceLock<Vec<Regex>> = OnceLock::new();
    R.get_or_init(|| {
        PATTERNS
            .iter()
            .filter_map(|p| Regex::new(&format!("(?i){p}")).ok())
            .collect()
    })
}

/// How many patterns compiled. A test asserts this equals the list, so a pattern that fails to compile
/// cannot silently weaken the filter.
pub fn pattern_count() -> (usize, usize) {
    (compiled().len(), PATTERNS.len())
}

/// True when the text reads like an instruction, a link, or markup.
pub fn directive(s: &str) -> bool {
    let (raw, folded) = (s, fold(s));
    compiled()
        .iter()
        .any(|r| r.is_match(raw) || r.is_match(&folded))
}
