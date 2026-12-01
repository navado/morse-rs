#!/usr/bin/env python3
"""Clean downloaded raw texts into one plain-text corpus per language.

Used by scripts/fetch-corpora.sh. Run with `python3 -I`. It only reads the
downloaded files as data (text, JSON, zip); nothing from them is executed.

Usage:
  clean-corpus.py titles <lang> <topics.txt> <langlinks.json>...  print wiki titles
  clean-corpus.py clean <lang> <rawdir> <outfile>      build data/lm/<lang>.txt

Raw layout understood by `clean`:
  <rawdir>/gutenberg/*.txt   Project Gutenberg plain-text books
  <rawdir>/wiki/*.json       MediaWiki API responses (prop=revisions wikitext,
                             or prop=extracts plain text)
  <rawdir>/aozora/*.zip      Aozora Bunko ruby text archives (Shift_JIS)
"""
import hashlib
import html
import json
import re
import sys
import unicodedata
import zipfile
from pathlib import Path

# ---------------------------------------------------------------- scripts
LATIN = ("de", "es", "pl", "sv", "no")
CYRILLIC = ("ru", "uk", "bg")


def is_target_letter(lang, ch):
    if not ch.isalpha():
        return False
    o = ord(ch)
    if lang in CYRILLIC:
        return 0x0400 <= o <= 0x04FF
    if lang == "el":
        return 0x0370 <= o <= 0x03FF or 0x1F00 <= o <= 0x1FFF
    if lang == "he":
        return 0x05D0 <= o <= 0x05EA
    if lang == "ar":
        return 0x0621 <= o <= 0x064A
    if lang == "fa":
        return 0x0621 <= o <= 0x064A or ch in "پچژگکیۀأإآ"
    if lang in LATIN:
        return ch.isalpha() and o <= 0x024F
    if lang == "ko":
        return 0xAC00 <= o <= 0xD7A3
    if lang == "ja":  # after kana conversion
        return 0x30A1 <= o <= 0x30FA or ch == "ー"
    if lang == "zh":
        return 0x4E00 <= o <= 0x9FFF
    raise ValueError(lang)


def is_source_letter(lang, ch):
    """Letters that count as 'own script' when judging a raw paragraph."""
    if lang == "ja":
        o = ord(ch)
        return (0x3041 <= o <= 0x30FF) or (0x4E00 <= o <= 0x9FFF) or ch in "々〆ヶ"
    return is_target_letter(lang, ch)


# Typographic / script-specific punctuation folded to the basic ASCII set.
PUNCT_MAP = {
    "«": '"', "»": '"', "„": '"', "“": '"', "”": '"', "‟": '"', "″": '"',
    "‚": "'", "‘": "'", "’": "'", "‹": "'", "›": "'", "ʼ": "'", "´": "'",
    "–": "-", "—": "-", "―": "-", "‐": "-", "‑": "-", "−": "-",
    "…": "...",
    "،": ",", "؛": ";", "؟": "?", "٫": ",", "۔": ".",
    "，": ",", "．": ".", "！": "!", "？": "?", "；": ";", "：": ":",
    "（": "(", "）": ")", "「": '"', "」": '"', "『": '"', "』": '"',
    "״": '"', "׳": "'", "־": "-",
}
BASIC_PUNCT = set(".,?!;:-()\"'")

# Arabic-Indic and Persian digits -> ASCII
for i in range(10):
    PUNCT_MAP[chr(0x0660 + i)] = str(i)
    PUNCT_MAP[chr(0x06F0 + i)] = str(i)
    PUNCT_MAP[chr(0xFF10 + i)] = str(i)

# Wikipedia trailing sections to cut (reference lists, links...).
STOP_SECTIONS = {
    "See also", "References", "Notes", "External links", "Further reading",
    "См. также", "Примечания", "Литература", "Ссылки", "Источники",
    "Див. також", "Примітки", "Література", "Посилання", "Джерела",
    "Вижте също", "Бележки", "Източници", "Външни препратки",
    "Δείτε επίσης", "Παραπομπές", "Σημειώσεις", "Βιβλιογραφία",
    "Εξωτερικοί σύνδεσμοι", "Πηγές",
    "ראו גם", "הערות שוליים", "קישורים חיצוניים", "לקריאה נוספת", "מקורות",
    "انظر أيضا", "انظر أيضًا", "المراجع", "مراجع", "وصلات خارجية", "مصادر",
    "جستارهای وابسته", "منابع", "پیوند به بیرون", "یادداشت\u200cها", "پانویس",
    "Siehe auch", "Literatur", "Weblinks", "Einzelnachweise", "Anmerkungen",
    "Véase también", "Referencias", "Enlaces externos", "Bibliografía",
    "Notas",
    "Zobacz też", "Przypisy", "Bibliografia", "Linki zewnętrzne",
    "Se även", "Referenser", "Källor", "Externa länkar", "Noter",
    "같이 보기", "각주", "참고 문헌", "외부 링크", "참고 자료",
    "脚注", "関連項目", "参考文献", "外部リンク", "注釈", "出典",
    "参见", "参考文献", "外部链接", "注释", "参考资料", "延伸阅读",
}

URL_RE = re.compile(r"(https?://|www\.)\S+")
BRACKET_REF_RE = re.compile(r"\[[^\]\n]{0,40}\]")
EN_STOP = {"the", "and", "of", "to", "is", "in", "that", "with", "was", "for"}


# ------------------------------------------------------------ extraction
def gutenberg_paragraphs(path):
    data = path.read_bytes()
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = data.decode("latin-1")
    lines = text.splitlines()
    start, end = 0, len(lines)
    for i, ln in enumerate(lines):
        if ln.startswith("*** START") or ln.startswith("***START"):
            start = i + 1
            break
    for i in range(start, len(lines)):
        if lines[i].startswith("*** END") or lines[i].startswith("***END"):
            end = i
            break
    paras, cur = [], []
    for ln in lines[start:end]:
        if ln.strip():
            cur.append(ln.strip())
        elif cur:
            paras.append(" ".join(cur))
            cur = []
    if cur:
        paras.append(" ".join(cur))
    # drop producer credits and English boilerplate
    junk = re.compile(r"(Produced by|E-text prepared|Transcriber|Project Runeberg|"
                      r"by [A-Z]|Contents$|CONTENTS$|Illustration)")
    return [p for p in paras if not junk.match(p)]


WT_COMMENT = re.compile(r"<!--.*?-->", re.S)
WT_DROP_TAGS = re.compile(
    r"<(ref|math|chem|gallery|timeline|score|syntaxhighlight|source|pre|code|"
    r"imagemap|mapframe|graph|templatedata|references)\b[^>]*?(/>|>.*?</\1\s*>)",
    re.S | re.I)
WT_TAG = re.compile(r"</?[a-zA-Z][^>]*>")
WT_TEMPLATE = re.compile(r"\{\{[^{}]*\}\}")
WT_TABLE = re.compile(r"\{\|(?:(?!\{\|).)*?\|\}", re.S)
WT_LINK = re.compile(r"\[\[([^\[\]]*)\]\]")
WT_EXTLINK = re.compile(r"\[(?:https?:)?//[^\s\]]*\s*([^\]]*)\]")


def _wikilink(m):
    inner = m.group(1)
    target = inner.split("|", 1)[0]
    if ":" in target.lstrip(":"):
        return ""  # file, category, interwiki, other namespaces
    return inner.rsplit("|", 1)[-1]


def wikitext_to_lines(text):
    text = WT_COMMENT.sub("", text)
    text = WT_DROP_TAGS.sub("", text)
    for _ in range(20):
        new = WT_TEMPLATE.sub("", text)
        new = re.sub(r"-\{[^{}]*\}-", "", new)
        if new == text:
            break
        text = new
    for _ in range(10):
        new = WT_TABLE.sub("", text)
        if new == text:
            break
        text = new
    for _ in range(5):
        new = WT_LINK.sub(_wikilink, text)
        if new == text:
            break
        text = new
    text = WT_EXTLINK.sub(lambda m: m.group(1), text)
    text = WT_TAG.sub("", text)
    text = html.unescape(text).replace("\u00a0", " ")
    text = re.sub(r"'{2,}", "", text)
    text = re.sub(r"__[A-Z]+__", "", text)
    out = []
    for ln in text.splitlines():
        s = ln.strip()
        if not s or s[0] in "|!{}" or s.startswith("[["):
            continue
        s = re.sub(r"^[*#:;]+\s*", "", s)
        out.append(s)
    return out


def wiki_paragraphs(path):
    d = json.loads(path.read_text(encoding="utf-8"))
    out = []
    pages = d.get("query", {}).get("pages", [])
    if isinstance(pages, dict):
        pages = list(pages.values())
    for p in pages:
        if "extract" in p:
            lines = p["extract"].splitlines()
        elif p.get("revisions"):
            lines = wikitext_to_lines(p["revisions"][0]["slots"]["main"]["content"])
        else:
            continue
        for ln in lines:
            s = ln.strip()
            if not s:
                continue
            m = re.match(r"^(=+)\s*(.*?)\s*=+$", s)
            if m:
                if m.group(2) in STOP_SECTIONS:
                    break
                continue  # headings themselves are dropped
            if "displaystyle" in s:
                continue
            out.append(s)
    return out


AOZORA_RUBY_BAR = re.compile(r"｜([^《｜\n]+)《([^》\n]+)》")
AOZORA_RUBY = re.compile(r"([一-鿿々〆ヶ]+)《([^》\n]+)》")
AOZORA_NOTE = re.compile(r"［＃[^］\n]*］")


def aozora_paragraphs(path):
    with zipfile.ZipFile(path) as z:
        name = next(n for n in z.namelist() if n.lower().endswith(".txt"))
        text = z.read(name).decode("cp932", errors="replace")
    lines = text.splitlines()
    # header: title/author, then a block delimited by lines of dashes
    dash = [i for i, ln in enumerate(lines[:80]) if re.match(r"^-{10,}", ln)]
    if len(dash) >= 2:
        lines = lines[dash[1] + 1:]
    body = []
    for ln in lines:
        if ln.startswith("底本："):
            break
        body.append(ln)
    out = []
    for ln in body:
        # use ruby readings in place of the kanji they annotate
        ln = AOZORA_RUBY_BAR.sub(lambda m: m.group(2), ln)
        ln = AOZORA_RUBY.sub(lambda m: m.group(2), ln)
        ln = re.sub(r"《[^》]*》", "", ln)
        ln = AOZORA_NOTE.sub("", ln).replace("｜", "").replace("※", "")
        if ln.strip():
            out.append(ln.strip())
    return out


# --------------------------------------------------------------- cleaning
_kks = None


def to_katakana(s):
    global _kks
    if _kks is None:
        import pykakasi  # build-time tool, installed in data/lm/venv
        _kks = pykakasi.kakasi()
    out = []
    for item in _kks.convert(s):
        kana = item["kana"]
        out.append(kana if kana else item["orig"])
    return "".join(out)


def own_script_ratio(lang, s):
    letters = [c for c in s if c.isalpha()]
    if not letters:
        return 0.0, 0
    own = sum(1 for c in letters if is_source_letter(lang, c))
    return own / len(letters), own


def filter_chars(lang, s):
    out = []
    for ch in s:
        ch = PUNCT_MAP.get(ch, ch)
        if len(ch) > 1:  # "..."
            out.append("。" if lang == "ja" else ch)
            continue
        if lang == "ja":
            o = ord(ch)
            if 0x3041 <= o <= 0x3096:  # stray hiragana -> katakana
                ch = chr(o + 0x60)
            if is_target_letter(lang, ch) or ch in "、。":
                out.append(ch)
            elif ch in ",":
                out.append("、")
            elif ch in ".!?":
                out.append("。")
            else:
                out.append(" ")
            continue
        if lang == "fa" and ch == "\u200c":
            out.append(" ")  # ZWNJ
            continue
        if unicodedata.category(ch) in ("Mn", "Cc", "Cf"):
            continue  # stress marks, niqqud, tashkeel, controls, soft hyphens
        if lang == "he" and 0x0591 <= ord(ch) <= 0x05C7:
            continue  # niqqud / cantillation
        if lang in ("ar", "fa") and (0x064B <= ord(ch) <= 0x065F or ch == "\u0640"):
            continue  # tashkeel, tatweel
        if is_target_letter(lang, ch) or ("0" <= ch <= "9") or ch in BASIC_PUNCT:
            out.append(ch)
        elif lang == "zh" and ch == "、":
            out.append(",")
        elif lang == "zh" and ch == "。":
            out.append(".")
        else:
            out.append(" ")
    s = "".join(out)
    s = re.sub(r"\s+", " ", s).strip()
    # tidy punctuation left behind by removed foreign words
    s = re.sub(r"\(\s*[,.;:\-\s]*\)", " ", s)
    s = re.sub(r"\s+([,.;:?!)])", r"\1", s)
    s = re.sub(r"([,;:])(?:\s*[,;:])+", r"\1", s)
    s = re.sub(r"\s+", " ", s).strip()
    return s


def clean_paragraph(lang, p):
    p = unicodedata.normalize("NFC", p)
    p = URL_RE.sub(" ", p)
    p = BRACKET_REF_RE.sub(" ", p)
    ratio, own = own_script_ratio(lang, p)
    if own < 3 or ratio < 0.7:
        return None
    if lang in LATIN:
        words = re.findall(r"[a-z]+", p.lower())
        if words and sum(w in EN_STOP for w in words) / len(words) > 0.12:
            return None  # English passage in a non-English book
    if lang == "ja":
        p = re.sub(r"[A-Za-zＡ-Ｚａ-ｚ]+", " ", p)
        p = to_katakana(p)
    s = filter_chars(lang, p)
    letters = sum(1 for c in s if is_target_letter(lang, c))
    if letters < 3 or letters < 0.5 * len(s.replace(" ", "")):
        return None
    return s


def cmd_clean(lang, rawdir, outfile):
    raw = Path(rawdir)
    sources = []
    for f in sorted((raw / "gutenberg").glob("*.txt")):
        sources.append((f, gutenberg_paragraphs))
    for f in sorted((raw / "aozora").glob("*.zip")):
        sources.append((f, aozora_paragraphs))
    for f in sorted((raw / "wiki").glob("*.json")):
        if f.name.startswith("langlinks"):
            continue
        sources.append((f, wiki_paragraphs))
    n_chars = 0
    seen = set()
    tmp = Path(outfile + ".tmp")
    with tmp.open("w", encoding="utf-8") as out:
        for f, extract in sources:
            for p in extract(f):
                s = clean_paragraph(lang, p)
                if s is None or s in seen:
                    continue
                seen.add(s)
                out.write(s + "\n")
                n_chars += len(s) + 1
    tmp.replace(outfile)
    print(f"{lang}: {len(sources)} source files -> {outfile} ({n_chars} chars)")


def cmd_titles(lang, topics_file, files):
    """Print the <lang> titles linked from the English topic list, in topic
    order, from en.wikipedia prop=langlinks responses."""
    links, alias = {}, {}
    for fn in files:
        q = json.loads(Path(fn).read_text(encoding="utf-8")).get("query", {})
        for p in q.get("pages", []):
            for ll in p.get("langlinks", []):
                if ll.get("lang") == lang:
                    links[p["title"]] = ll["title"]
        for key in ("normalized", "redirects"):
            for r in q.get(key, []):
                alias[r["from"]] = r["to"]
    seen = set()
    topics = [t.strip() for t in Path(topics_file).read_text(encoding="utf-8").splitlines() if t.strip()]
    # fixed pseudo-random order so that a per-language cap still covers
    # every subject area of the list
    topics.sort(key=lambda t: hashlib.sha1(t.encode("utf-8")).hexdigest())
    for t in topics:
        for _ in range(3):
            t = alias.get(t, t)
        if t in links and links[t] not in seen:
            seen.add(links[t])
            print(links[t])


def main():
    if len(sys.argv) >= 5 and sys.argv[1] == "titles":
        cmd_titles(sys.argv[2], sys.argv[3], sys.argv[4:])
    elif len(sys.argv) == 5 and sys.argv[1] == "clean":
        cmd_clean(sys.argv[2], sys.argv[3], sys.argv[4])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
