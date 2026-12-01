#!/usr/bin/env bash
# Download raw texts for the per-language character n-gram models (M7) and
# build one cleaned UTF-8 corpus per language in data/lm/<lang>.txt.
#
#   bash scripts/fetch-corpora.sh            # all languages
#   bash scripts/fetch-corpora.sh ru ja      # only some languages
#
# Idempotent: every download is skipped when its target file already exists,
# so a rerun only re-does the (cheap) cleaning step. Sources and licences are
# listed in packs/SOURCES.md. Downloaded files are only ever read as data.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LM="$ROOT/data/lm"
RAW="$LM/raw"
CLEAN="$ROOT/scripts/clean-corpus.py"
UA="morse-lm-builder/0.1"
GUT="https://gutenberg.pglaf.org"
SLEEP="${FETCH_SLEEP:-0.5}"
WIKI_SLEEP="${WIKI_SLEEP:-1.2}"  # Wikimedia rate-limits anonymous API clients

ALL_LANGS=(ru uk bg el he ar fa de es pl sv ko ja zh)
LANGS=("$@")
[ ${#LANGS[@]} -eq 0 ] && LANGS=("${ALL_LANGS[@]}")

mkdir -p "$RAW"

# fetch URL DEST: download once (atomic rename), politely.
fetch() {
  local url="$1" dest="$2"
  [ -s "$dest" ] && return 0
  mkdir -p "$(dirname "$dest")"
  if curl -fsSL --retry 3 --retry-delay 5 -A "$UA" -o "$dest.part" "$url"; then
    mv "$dest.part" "$dest"
  else
    rm -f "$dest.part"
    echo "WARN: failed $url" >&2
    return 1
  fi
  sleep "$SLEEP"
}

# wiki_api APIURL DEST key=value... : MediaWiki API POST (url-encoded params).
# Wikimedia answers 429 to bursts from anonymous clients, so wait and retry.
wiki_api() {
  local url="$1" dest="$2" try; shift 2
  [ -s "$dest" ] && return 0
  mkdir -p "$(dirname "$dest")"
  local args=()
  for kv in "$@"; do args+=(--data-urlencode "$kv"); done
  for try in 1 2 3 4 5 6 7 8 9 10; do
    if curl -fsS -A "$UA" "${args[@]}" -o "$dest.part" "$url" 2>/dev/null; then
      mv "$dest.part" "$dest"
      sleep "$WIKI_SLEEP"
      return 0
    fi
    rm -f "$dest.part"
    sleep $((15 * try))
  done
  echo "WARN: failed $url $*" >&2
  return 1
}

# Project Gutenberg book by number from the pglaf mirror (UTF-8 "-0" file,
# falling back to the Latin-1 "-8" file).
gutenberg() {
  local lang="$1" id="$2" dir="" i
  local dest="$RAW/$lang/gutenberg/$id.txt"
  [ -s "$dest" ] && return 0
  for ((i = 0; i < ${#id} - 1; i++)); do dir+="${id:$i:1}/"; done
  fetch "$GUT/$dir$id/$id-0.txt" "$dest" 2>/dev/null ||
    fetch "$GUT/$dir$id/$id-8.txt" "$dest" || true
}

# Aozora Bunko ruby-text zip (public domain Japanese works).
aozora() {
  local path="$1"
  fetch "https://www.aozora.gr.jp/cards/$path" "$RAW/ja/aozora/$(basename "$path")" || true
}

# Wikipedia: resolve the fixed English topic list (below) to <lang> titles via
# en.wikipedia langlinks (titles.txt keeps the resolved list), then fetch the
# articles' current wikitext 20 per request. zh instead uses one plain-text
# extract per article, converted to simplified characters (variant=zh-cn).
TOPICS="$RAW/wiki-topics.txt"
wikipedia() {
  local lang="$1" max="$2" wdir="$RAW/$1/wiki" b=0
  mkdir -p "$wdir"
  if [ ! -s "$wdir/titles.txt" ]; then
    local batches=()
    while IFS= read -r chunk; do
      b=$((b + 1))
      wiki_api "https://en.wikipedia.org/w/api.php" "$wdir/langlinks-$b.json" \
        action=query prop=langlinks format=json formatversion=2 redirects=1 \
        lllimit=max "lllang=$lang" "titles=$chunk"
      batches+=("$wdir/langlinks-$b.json")
    done < <(awk 'NF { a = a (n ? "|" : "") $0; n++ } n == 50 { print a; a = ""; n = 0 }
                END { if (n) print a }' "$TOPICS")
    python3 -I "$CLEAN" titles "$lang" "$TOPICS" "${batches[@]}" > "$wdir/titles.txt.part"
    mv "$wdir/titles.txt.part" "$wdir/titles.txt"
  fi
  if [ "$lang" = zh ]; then
    local n=0 title
    while IFS= read -r title; do
      n=$((n + 1))
      [ "$n" -gt "$max" ] && break
      wiki_api "https://zh.wikipedia.org/w/api.php" "$wdir/page-$(printf %04d "$n").json" \
        action=query prop=extracts explaintext=1 format=json formatversion=2 \
        redirects=1 variant=zh-cn "titles=$title" || true
    done < "$wdir/titles.txt"
    return 0
  fi
  b=0
  while IFS= read -r chunk; do
    b=$((b + 1))
    wiki_api "https://$lang.wikipedia.org/w/api.php" "$wdir/rev-$(printf %03d "$b").json" \
      action=query prop=revisions rvprop=content rvslots=main format=json \
      formatversion=2 redirects=1 "titles=$chunk" || true
  done < <(head -n "$max" "$wdir/titles.txt" |
           awk 'NF { a = a (n ? "|" : "") $0; n++ } n == 20 { print a; a = ""; n = 0 }
                END { if (n) print a }')
}

# ------------------------------------------------------------------ topics
cat > "$TOPICS" <<'EOF'
Earth
Moon
Sun
Solar System
Mars
Jupiter
Venus
Saturn
Universe
Galaxy
Milky Way
Star
Comet
Ocean
Pacific Ocean
Atlantic Ocean
Indian Ocean
Arctic
Antarctica
Africa
Asia
Europe
North America
South America
Australia
Mountain
Mount Everest
Alps
Himalayas
Volcano
Earthquake
River
Nile
Amazon River
Danube
Volga
Lake Baikal
Mediterranean Sea
Black Sea
Desert
Sahara
Forest
Island
Climate
Weather
Rain
Snow
Wind
Water
Fire
Air
Iron
Gold
Silver
Copper
Salt
Oxygen
Hydrogen
Carbon
Energy
Electricity
Magnetism
Light
Sound
Gravity
Time
Physics
Chemistry
Biology
Mathematics
Geometry
Astronomy
Geography
History
Philosophy
Medicine
Language
Alphabet
Writing
Book
Library
Literature
Poetry
Music
Painting
Sculpture
Architecture
Theatre
Film
Photography
Dance
Science
Technology
Computer
Internet
Telephone
Telegraphy
Morse code
Radio
Television
Electric battery
Steam engine
Railway
Ship
Aircraft
Automobile
Bicycle
Bridge
Road
Wheel
Printing press
Paper
Clock
Calendar
Agriculture
Bread
Rice
Wheat
Tea
Coffee
Wine
Beer
Milk
Cheese
Apple
Potato
Tomato
Horse
Dog
Cat
Cattle
Sheep
Bird
Fish
Bee
Wolf
Bear
Lion
Tiger
Elephant
Whale
Tree
Flower
Rose
Human
Heart
Brain
Blood
Eye
Disease
Cancer
Tuberculosis
Vaccine
Family
Child
Marriage
City
Village
House
School
University
Money
Trade
Economy
Bank
Tax
Law
State
Democracy
Monarchy
Republic
War
Peace
Army
Navy
Religion
Christianity
Islam
Buddhism
Judaism
Hinduism
God
Bible
Quran
Football
Olympic Games
Chess
Ancient Greece
Ancient Rome
Roman Empire
Byzantine Empire
Ottoman Empire
Mongol Empire
Middle Ages
Renaissance
Industrial Revolution
French Revolution
World War I
World War II
Cold War
United Nations
European Union
Russia
Ukraine
Bulgaria
Greece
Israel
Egypt
Iran
Iraq
Turkey
Saudi Arabia
Germany
France
Spain
Italy
Poland
Sweden
Norway
Finland
United Kingdom
United States
Canada
Mexico
Brazil
Argentina
China
Japan
Korea
India
Indonesia
Moscow
Kyiv
Sofia
Athens
Jerusalem
Cairo
Tehran
Baghdad
Berlin
Vienna
Madrid
Warsaw
Stockholm
London
Paris
Rome
Istanbul
New York City
Tokyo
Beijing
Seoul
Alexander the Great
Julius Caesar
Napoleon
Charlemagne
Genghis Khan
Christopher Columbus
Leonardo da Vinci
Michelangelo
William Shakespeare
Johann Wolfgang von Goethe
Leo Tolstoy
Fyodor Dostoevsky
Alexander Pushkin
Miguel de Cervantes
Homer
Aristotle
Plato
Socrates
Confucius
Isaac Newton
Albert Einstein
Galileo Galilei
Nicolaus Copernicus
Charles Darwin
Marie Curie
Dmitri Mendeleev
Thomas Edison
Nikola Tesla
Samuel Morse
Guglielmo Marconi
Johann Sebastian Bach
Wolfgang Amadeus Mozart
Ludwig van Beethoven
Pyotr Ilyich Tchaikovsky
Frédéric Chopin
Yuri Gagarin
Moon landing
Titanic
Pyramids of Giza
Great Wall of China
Silk Road
Vikings
Dinosaur
Evolution
Atom
Cell (biology)
DNA
Photosynthesis
Electron
Speed of light
Theory of relativity
Number
Prime number
Pi
Algebra
Democracy
Human rights
Universal Declaration of Human Rights
EOF

# ------------------------------------------------------------------ sources
fetch_lang() {
  local lang="$1"
  case "$lang" in
    ru) wikipedia ru 60 ;;
    uk) wikipedia uk 80 ;;
    bg)
      for id in 2790 2890 3433 4909; do gutenberg bg "$id"; done
      wikipedia bg 100 ;;
    el) wikipedia el 100 ;;
    he) wikipedia he 100 ;;
    ar) wikipedia ar 100 ;;
    fa) wikipedia fa 120 ;;
    de)
      for id in 5323 53628 46184 75277 74008 34811 2229 22367 69327; do
        gutenberg de "$id"; done ;;
    es)
      for id in 79346 73322 71469 75814 79315 74881 71250 69089 17223; do
        gutenberg es "$id"; done ;;
    pl)
      for id in 34079 31536 34635 38459 8119 35301; do gutenberg pl "$id"; done
      wikipedia pl 50 ;;
    sv)
      for id in 57052 51440 30078 48052 46538 31047 29935; do
        gutenberg sv "$id"; done ;;
    ko) wikipedia ko 160 ;;
    ja)
      for p in 000148/files/773_ruby_5968.zip 000148/files/789_ruby_5639.zip \
               000148/files/752_ruby_2438.zip 000148/files/794_ruby_4237.zip \
               000148/files/56143_ruby_50824.zip 000879/files/127_ruby_150.zip \
               000879/files/92_ruby_164.zip 000081/files/456_ruby_145.zip \
               000035/files/1567_ruby_4948.zip 000035/files/301_ruby_5915.zip \
               000129/files/676_ruby_23235.zip; do
        aozora "$p"; done
      wikipedia ja 60 ;;
    zh) wikipedia zh 26 ;;
    *) echo "unknown language $lang" >&2; return 1 ;;
  esac
}

# Unicode Unihan database (for the Chinese telegraph code table).
fetch "https://www.unicode.org/Public/UCD/latest/ucd/Unihan.zip" "$RAW/unihan/Unihan.zip"
[ -f "$RAW/unihan/Unihan_OtherMappings.txt" ] || unzip -o -q "$RAW/unihan/Unihan.zip" Unihan_OtherMappings.txt -d "$RAW/unihan"

# pykakasi (GPL-3.0, build tool only) for kanji -> katakana readings.
VENV="$LM/venv"
for lang in "${LANGS[@]}"; do
  if [ "$lang" = ja ] && [ ! -x "$VENV/bin/python" ]; then
    python3 -m venv "$VENV"
    "$VENV/bin/pip" install -q pykakasi
  fi
done

for lang in "${LANGS[@]}"; do
  echo "== $lang: fetching"
  fetch_lang "$lang"
  py=python3
  [ "$lang" = ja ] && py="$VENV/bin/python"
  "$py" -I "$CLEAN" clean "$lang" "$RAW/$lang" "$LM/$lang.txt"
done

# Then build the packs (only the first 90 % of each corpus trains them):
#   cargo run --release -p morse-eval --bin build-pack -- --corpora data/lm --out packs
