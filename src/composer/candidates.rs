use super::{is_kana_char, Candidate, CandidateEngine, Composer, EngineRank, Phase, Selection, Source, Stage, Typing, SYMBOL_WORD_MAX};
use crate::deps::Lexicon;
use crate::kkc::elem::{is_hiragana, is_kanji};
use crate::romaji_converter::RomajiConverter;
use crate::translit;

/// 1 回の変換で入れる絵文字の上限
const EMOJI_LIMIT: usize = 5;
/// 絵文字より前に並べるエンジン候補の数
const EMOJI_AFTER_ENGINE: usize = 3;

impl<E: CandidateEngine, L: Lexicon> Composer<E, L> {
    pub fn alternative(&self, marked: &str) -> Option<String> {
        if self.has_romaji() || self.pin.is_some() || !self.live_split.is_empty() {
            return None;
        }
        if marked == self.hiragana && let Some(suffix) = self.engine.noun_suffix(marked)
            && self.candidates().iter().any(|c| c.text == suffix)
        {
            return Some(suffix);
        }
        let raw = self.raw();
        if self.is_english_word_raw(&raw) && raw.bytes().all(|b| b.is_ascii_lowercase()) {
            if raw != marked {
                return Some(raw);
            }
            if !self.hiragana.is_empty() && self.hiragana.chars().all(super::is_kana_letter) {
                return Some(self.hiragana.clone());
            }
        }
        let [first, second, ..] = self.candidates() else { return None };
        let ending = marked.trim_start_matches(is_kanji);
        (first.text == marked && second.text != marked
            && !ending.is_empty() && ending.len() < marked.len() && ending.chars().all(is_hiragana)
            && second.text.starts_with(is_kanji) && second.text.trim_start_matches(is_kanji) == ending)
            .then(|| second.text.clone())
    }

    /// 最初の変換。保留中のリランキングを反映し、raw 候補を第 1 候補の直後に入れて先頭を選ぶ。
    pub fn begin_conversion(&mut self) -> bool {
        self.open_list(true)
    }

    /// ↓ の提案を確定するために一覧を組み立てる。一覧は見せないので、文は作らない。
    pub fn begin_accepting(&mut self) -> bool {
        self.open_list(false)
    }

    fn open_list(&mut self, generate: bool) -> bool {
        self.unpin();
        let mut kept = None;
        if let Stage::Transliterated { kept: k, .. } = &mut self.stage {
            kept = k.take();
            self.stage = Stage::Editing;
        }
        let phase = self.phase();
        if phase == Phase::Literal {
            let list = self.literal_candidates();
            self.stage = Stage::Selecting(Selection { list, cursor: 0, window: false, scrolled: false });
            return true;
        }
        if !matches!(
            phase,
            Phase::Composing | Phase::Reverted | Phase::Dangling | Phase::Mixed
        ) {
            return false;
        }
        if let Stage::Reverted { kept: k } = &mut self.stage {
            kept = k.take();
        }
        if self.typing == Typing::English && matches!(self.stage, Stage::Editing) && self.reading.list.is_empty() {
            // 英語を打っている間は変換していない。候補を求められたときに読みを変換する。
            self.reading.list = self.convert_reading();
        }
        let from_reading = kept.is_none() && matches!(phase, Phase::Composing | Phase::Reverted);
        let mut list = kept.unwrap_or_else(|| self.reading.list.clone());
        if phase == Phase::Mixed && !list.iter().any(|c| c.text == self.hiragana) {
            // 表示中のかな混じりを第 1 候補にし、raw はその直後に並べる。
            list.push(Candidate {
                text: self.hiragana.clone(),
                source: Source::MixedReading,
            });
        }
        self.insert_kana_fallback(&mut list, phase);
        // 英単語は raw より前に並べたいので、先に raw を入れてから第 1 候補の直後へ割り込ませる。
        self.insert_raw_candidate(&mut list, phase, true);
        self.insert_english_candidates(&mut list, phase);
        self.insert_emoji_candidates(&mut list, phase);
        self.insert_symbol_word_candidates(&mut list, phase);
        // 英単語でない raw は絵文字の位置に影響しないよう、最後に末尾へ足す。
        self.insert_raw_candidate(&mut list, phase, false);
        // 文節を差し替えた候補は、ここまでに作った一覧の後ろに足す (前の候補の番号を動かさない)。
        if from_reading {
            if let Some(suffix) = self.engine.noun_suffix(&self.hiragana)
                && let Some(i) = list.iter().position(|c| c.text == suffix)
                && i > 1
            {
                list[1..=i].rotate_right(1);
            }
            self.insert_surnames(&mut list);
            let mut shown: Vec<String> = list.iter().map(|c| c.text.clone()).collect();
            let swapped = self.engine.swapped_candidates(self.reading.generation, &shown);
            list.extend(swapped.into_iter().map(|(index, text)| Candidate { text, source: Source::Engine(EngineRank(index)) }));
            // 作った文は最後に置く。番号は動かず、↑ 1 回で届く。
            shown.extend(list[shown.len()..].iter().map(|c| c.text.clone()));
            if generate
                && let Some(text) = self.engine.generated_candidate(self.reading.generation, &self.hiragana, &shown)
            {
                list.push(Candidate { text, source: Source::Generated });
            }
        }
        if list.is_empty() {
            return false;
        }
        self.stage = Stage::Selecting(Selection { list, cursor: 0, window: false, scrolled: false });
        true
    }

    /// 大文字で始まる英字だけの組成の候補。打った綴りを先頭に、小文字のローマ字として全部かなに読めるときだけ、その変換を続ける (Kyou → 今日)。
    fn literal_candidates(&mut self) -> Vec<Candidate> {
        let raw = self.hiragana.clone();
        let mut list = vec![Candidate { text: raw.clone(), source: Source::Raw }];
        let mut romaji = RomajiConverter::new();
        let mut reading: String = raw.to_ascii_lowercase().chars().filter_map(|c| romaji.process_input(c)).collect();
        reading.extend(romaji.flush());
        if reading.is_empty() || !reading.chars().all(is_kana_char) {
            return list;
        }
        self.reset_candidates();
        list.extend(self.convert_mixed("", &reading).into_iter().filter(|c| c.text != raw));
        let katakana = translit::to_katakana(&reading);
        for (text, source) in [(reading, Source::Hiragana), (katakana, Source::Katakana)] {
            if !list.iter().any(|c| c.text == text) {
                list.push(Candidate { text, source });
            }
        }
        list
    }

    /// 次の候補へ進み(末尾なら先頭へ戻り)、候補ウィンドウを出す状態にする。
    pub fn advance(&mut self) -> bool {
        let Stage::Selecting(s) = &mut self.stage else {
            return false;
        };
        let next = (s.cursor + 1) % s.list.len();
        s.move_to(next);
        true
    }

    /// 前の候補へ戻り(先頭なら末尾へ回り)、候補ウィンドウを出す状態にする。
    pub fn retreat(&mut self) -> bool {
        let Stage::Selecting(s) = &mut self.stage else {
            return false;
        };
        let prev = (s.cursor + s.list.len() - 1) % s.list.len();
        s.move_to(prev);
        true
    }

    /// 数字キーが画面の行番号と一致するか。パネルが一度もスクロールしていない (カーソルが先頭 9 件の中だけにいた) ときだけ true。
    pub fn digits_pick(&self) -> bool {
        matches!(&self.stage, Stage::Selecting(s) if !s.scrolled)
    }

    pub fn select_candidate(&mut self, index: usize) -> bool {
        let Stage::Selecting(s) = &mut self.stage else {
            return false;
        };
        if index >= s.list.len() {
            return false;
        }
        s.move_to(index);
        true
    }

    pub fn select_candidate_text(&mut self, text: &str) -> bool {
        match self.candidates().iter().position(|c| c.text == text) {
            Some(index) => self.select_candidate(index),
            None => false,
        }
    }

    /// 組成全体がカタカナ語として引ける場合、英単語を第 1 候補の直後に入れる (raw はその後ろ)。
    fn insert_english_candidates(&self, list: &mut Vec<Candidate>, phase: Phase) {
        if matches!(phase, Phase::Dangling | Phase::Mixed) || self.is_symbol() {
            return;
        }
        let words = self.lexicon.english_for(&translit::to_katakana(&self.hiragana));
        let position = list.len().min(1);
        let fresh: Vec<Candidate> = words
            .into_iter()
            .filter(|w| !Self::claim_slot(list, w, position))
            .map(|text| Candidate {
                text,
                source: Source::Loanword,
            })
            .collect();
        list.splice(position..position, fresh);
    }

    /// 組成全体が絵文字の読みと一致する場合、絵文字を最大 EMOJI_LIMIT 件入れる。
    fn insert_emoji_candidates(&self, list: &mut Vec<Candidate>, phase: Phase) {
        if matches!(phase, Phase::Dangling | Phase::Mixed) || self.is_symbol() {
            return;
        }
        let fresh: Vec<Candidate> = self.lexicon.emoji_for(&self.hiragana)
            .into_iter()
            .filter(|e| !Self::claim_slot(list, e, Self::emoji_position(list)))
            .take(EMOJI_LIMIT)
            .map(|text| Candidate {
                text,
                source: Source::Emoji,
            })
            .collect();
        // 絵文字は、上位 3 件のエンジン候補と英単語・raw の後ろに入れる (3 番目より前には入れない)。
        let position = Self::emoji_position(list);
        list.splice(position..position, fresh);
    }

    /// engine の辞書にある記号語 (かっこ -> `()`、かお -> 顔文字。変換からは外してある) を、辞書の順に最大 SYMBOL_WORD_MAX 件、
    /// エンジン候補と絵文字のあと・末尾の raw の前に入れる。手書きの記号の呼び名と絵文字の位置や上限は変えず、実語の順位も押し下げない。
    fn insert_symbol_word_candidates(&self, list: &mut Vec<Candidate>, phase: Phase) {
        if matches!(phase, Phase::Dangling | Phase::Mixed) || self.is_symbol() {
            return;
        }
        let mut fresh: Vec<Candidate> = Vec::new();
        for text in self.engine.symbols_for(&self.hiragana) {
            if fresh.len() < SYMBOL_WORD_MAX && !list.iter().chain(&fresh).any(|c| c.text == text) {
                fresh.push(Candidate { text, source: Source::Emoji });
            }
        }
        let position = list.len() - usize::from(list.last().is_some_and(|c| c.source == Source::Raw));
        list.splice(position..position, fresh);
    }

    fn insert_surnames(&self, list: &mut Vec<Candidate>) {
        let names = self.engine.surnames_for(&self.hiragana);
        if names.is_empty() || list.is_empty() {
            return;
        }
        // 最初のページに姓が一つもなければ第 1 候補の直後から補う。
        // 既に姓があるときは先頭 6 件と表示中の姓の番号を保つ。
        let mut pos = list.iter().take(9).rposition(|c| names.iter().any(|(name, _)| name == &c.text)).map_or(1, |i| (i + 1).max(6));
        for (text, preferred) in names {
            let candidate = match list.iter().position(|c| c.text == text) {
                Some(i) if !preferred || i < 9 || pos >= 9 => continue,
                Some(i) => list.remove(i),
                None => Candidate { text, source: Source::Surname },
            };
            let end = list.len() - usize::from(list.last().is_some_and(|c| c.source == Source::Raw));
            if preferred && pos < 9 {
                list.insert(pos.min(end), candidate);
                pos += 1;
            } else {
                list.insert(end, candidate);
            }
        }
    }

    fn emoji_position(list: &[Candidate]) -> usize {
        let engine = list.iter().filter(|c| c.engine_rank().is_some()).count();
        let extras = list.len() - engine;
        (extras + engine.min(EMOJI_AFTER_ENGINE)).max(3).min(list.len())
    }

    /// `text` が `position` より前に既にあれば true (呼び出し側は足さない)。`position` 以降にエンジン候補として居るなら、その複製を消して
    /// false を返す (呼び出し側が決まった位置に入れる)。消す候補は後ろの重複なので、他の候補の `EngineRank` (engine の添字) は変わらない。
    fn claim_slot(list: &mut Vec<Candidate>, text: &str, position: usize) -> bool {
        if list.iter().take(position).any(|c| c.text == text) {
            return true;
        }
        match list.iter().skip(position).position(|c| c.text == text) {
            Some(i) if list[position + i].engine_rank().is_some() => {
                list.remove(position + i);
                false
            }
            Some(_) => true,
            None => false,
        }
    }

    /// エンジンが候補を 1 つも返さなかったとき (辞書が開けない・未知の読みなど) に、ひらがなとカタカナを候補にする。
    /// これがないと raw (ローマ字) が唯一の候補になり、Space+Enter で日本語がローマ字に化ける。
    fn insert_kana_fallback(&self, list: &mut Vec<Candidate>, phase: Phase) {
        let unconverted = list.iter().all(|c| c.engine_rank().is_none());
        if !unconverted || self.is_symbol() || !matches!(phase, Phase::Composing | Phase::Reverted) {
            return;
        }
        let forms = [
            (self.hiragana.clone(), Source::Hiragana),
            (translit::to_katakana(&self.hiragana), Source::Katakana),
        ];
        for (text, source) in forms {
            if !text.is_empty() && !list.iter().any(|c| c.text == text) {
                list.push(Candidate { text, source });
            }
        }
    }

    /// raw を入れる。Dangling は先頭、英単語なら第 2 候補 (`early` の回)、それ以外は末尾 (`!early` の回)。
    /// 英単語でない raw (kazu, dei) は候補としてはノイズなので末尾に回す (消さない)。
    fn insert_raw_candidate(&self, list: &mut Vec<Candidate>, phase: Phase, early: bool) {
        let raw = self.raw();
        if raw.is_empty() || self.is_symbol() {
            return;
        }
        let is_early = phase == Phase::Dangling || self.is_english_word_raw(&raw);
        if is_early != early {
            return;
        }
        let position = match phase {
            Phase::Dangling => 0,
            _ if early => list.len().min(1),
            _ => list.len(),
        };
        // エンジンが同じ ASCII 候補 (branch) を後ろに出していたら、その複製を消して raw の位置に入れる (広い N-best で起きる)。
        if Self::claim_slot(list, &raw, position) {
            return;
        }
        list.insert(
            position,
            Candidate {
                text: raw,
                source: Source::Raw,
            },
        );
    }
}
