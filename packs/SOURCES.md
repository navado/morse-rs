# Corpus sources for the character n-gram language models (M7)

Licences of the resulting packs: see [LICENSE](LICENSE) in this directory (de, es, sv: MIT; packs trained in part on Wikipedia: CC BY-SA 4.0; zh also Unicode License v3).

Raw texts are downloaded and cleaned by `scripts/fetch-corpora.sh` (cleaning: `scripts/clean-corpus.py`) into `data/lm/raw/<lang>/` and `data/lm/<lang>.txt` (git-ignored). The texts themselves are not redistributed; only statistics derived from them are shipped in packs. Character counts are of the cleaned file (NFC, including newlines) as produced on 2026-12-01.

Licences in short:

- **Project Gutenberg** books: public domain in the USA; all authors and translators listed died before 1956, so the works are also public domain in the EU / life+70 countries. Downloaded from the mirror `https://gutenberg.pglaf.org/` (Gutenberg header/footer stripped, which removes the PG trademark text).
- **Aozora Bunko** (青空文庫) works: public domain (authors died 1916-1948, out of copyright in Japan and elsewhere).
- **Wikipedia** article text: CC BY-SA 4.0 (https://creativecommons.org/licenses/by-sa/4.0/); attribution = the article titles listed below on `https://<lang>.wikipedia.org/wiki/<title>` and their history pages. Fetched as current wikitext through the MediaWiki API (`action=query&prop=revisions&rvprop=content&rvslots=main`, 20 titles per request; for zh `prop=extracts&explaintext=1&variant=zh-cn`). Titles come from a fixed list of ~330 English topics in `scripts/fetch-corpora.sh`, mapped via en.wikipedia langlinks, put into a fixed hash order, and the first N are taken; the resolved list is kept in `data/lm/raw/<lang>/wiki/titles.txt`. Article revisions are whatever was current on the download date, so a fresh download will differ slightly.
- **pykakasi** (https://pypi.org/project/pykakasi/, GPL-3.0): used only as a build tool (installed in `data/lm/venv`) to convert Japanese kanji/hiragana to katakana. None of its code or dictionary data is shipped.

## Unicode Unihan database

- https://www.unicode.org/Public/UCD/latest/ucd/Unihan.zip -> `data/lm/raw/unihan/Unihan.zip` (used for the Chinese telegraph code, `kMainlandTelegraph`/`kTaiwanTelegraph` fields). Licence: Unicode License v3 (https://www.unicode.org/license.txt). © Unicode, Inc.

## ru - Russian

Cleaned size: ~2.10M characters (`data/lm/ru.txt`).

- Wikipedia (ru.wikipedia.org), 60 articles, CC BY-SA 4.0: Берлин, Музыка, Антарктида, Остров, Индийский океан, Александр Македонский, Колесо, Карл Великий, Часы, Альпы, Амазонка, Гималаи, Дождь, Шекспир, Уильям, Возрождение, Овца, Злокачественная опухоль, Викинги, Чингисхан, Военно-морской флот, Слоновые, Атлантический океан, Марс, Алгебра, Нью-Йорк, Египет, Ирак, Африка, Германия, Солнечная система, Простое число, Село, Танец, Ветер, Бетховен, Людвиг ван, Наполеон I, Болезнь, Великая французская революция, Домашний бык, Вакцина, Рыбы, Испания, Средние века, Европейский союз, Париж, Деньги, Скорость света, Кровь, Дарвин, Чарлз, Сердце, Северная Америка, Бумага, Конфуций, Дунай, Домашняя лошадь, Каир, Киты, Великая Китайская стена, Погода, Письмо (письменность)

## uk - Ukrainian

Cleaned size: ~2.45M characters (`data/lm/uk.txt`).

- Wikipedia (uk.wikipedia.org), 80 articles, CC BY-SA 4.0: Музика, Берлін, Острів, Альпи, Гімалаї, Антарктида, Індійський океан, Амазонка, Дощ, Вільям Шекспір, Відродження, Александр Македонський, Карл I Великий, Годинник, Чингісхан, Вікінги, Вівця, Військово-морські сили, Колесо, Злоякісна пухлина, Німеччина, Сонячна система, Марс (планета), Нью-Йорк, Африка, Атлантичний океан, Алгебра, Єгипет, Наполеон, Ірак, Вітер, Хвороба, Людвіг ван Бетховен, Просте число, Село, Французька революція, Вакцини, Корова, Танець, Слон, Іспанія, Париж, Європейський Союз, Північна Америка, Погода, Середньовіччя, Папір, Дунай, Чарлз Дарвін, Конфуцій, Кінь свійський, Серце, Риби, Швидкість світла, Кров, Гроші, Великий китайський мур, Каїр, Кити, Письмо, Астрономія, Арістотель, Ісаак Ньютон, Чорне море, Індонезія, Бразилія, Аргентина, Мідь, Мікеланджело Буонарроті, Галілео Галілей, Друга світова війна, Міст, Судно, Миколай Коперник, Багдад, Еверест, Електрон, Мир, Шлях (дорога), Батарея (електрика)

## bg - Bulgarian

Cleaned size: ~2.38M characters (`data/lm/bg.txt`).

- Project Gutenberg #2790: *Стихотворения (Poems)*, Христо Ботев / Hristo Botev. https://gutenberg.pglaf.org/2/7/9/2790/2790-0.txt - public domain
- Project Gutenberg #2890: *Епопея на забравените*, Иван Вазов / Ivan Vazov. https://gutenberg.pglaf.org/2/8/9/2890/2890-0.txt - public domain
- Project Gutenberg #3433: *Епически песни*, Пенчо Славейков / Pencho Slaveykov. https://gutenberg.pglaf.org/3/4/3/3433/3433-0.txt - public domain
- Project Gutenberg #4909: *Олаф ван Гелдерн*, Пенчо Славейков / Pencho Slaveykov. https://gutenberg.pglaf.org/4/9/0/4909/4909-0.txt - public domain
- Wikipedia (bg.wikipedia.org), 100 articles, CC BY-SA 4.0: Музика, Остров, Берлин, Карл Велики, Ренесанс, Дъжд, Хималаи, Александър III Македонски, Уилям Шекспир, Индийски океан, Часовник, Алпи, Амазонка, Антарктида, Военноморски сили, Викинги, Чингис хан, Рак (болест), Овца, Колело, Марс, Слънчева система, Просто число, Африка, Германия, Село, Танц, Наполеон I, Египет, Вятър, Ирак, Слон, Ню Йорк, Болест, Лудвиг ван Бетховен, Алгебра, Атлантически океан, Френска революция, Домашно говедо, Ваксина, Северна Америка, Париж, Испания, Средновековие, Европейски съюз, Дунав, Кон, Скорост на светлината, Риба, Кит, Конфуций, Кайро, Чарлз Дарвин, Хартия, Велика китайска стена, Пари, Кръв, Сърце, Време (метеорология), Писане, Астрономия, Николай Коперник, Аристотел, Втора световна война, Мост, Черно море, Аржентина, Електрон, Галилео Галилей, Микеланджело Буонароти, Път, Багдад, Еверест, Бразилия, Исак Нютон, Индонезия, Кораб, Мед, Батерия, Мир, Философия, Атом, Град, Гърция, Скулптура, Мексико, Лондон, Климат, Платон, Слънце, Ябълка, Христофор Колумб, Израел, Готварска сол, Поезия, Водород, Енергия, Вселена, Титаник, Морзова азбука

## el - Greek (modern, monotonic)

Cleaned size: ~2.43M characters (`data/lm/el.txt`).

- Wikipedia (el.wikipedia.org), 100 articles, CC BY-SA 4.0: Μουσική, Αλέξανδρος ο Μέγας, Ανταρκτική, Καρλομάγνος, Ουίλλιαμ Σαίξπηρ, Βίκινγκ, Άλπεις, Αναγέννηση, Νησί, Βερολίνο, Ινδικός Ωκεανός, Καρκίνος, Ρολόι, Αμαζόνιος, Πολεμικό ναυτικό, Βροχή, Πρόβατο, Ιμαλάια, Τζένγκις Χαν, Τροχός, Αίγυπτος, Γερμανία, Νέα Υόρκη, Χορός, Ναπολέων Βοναπάρτης, Άνεμος, Αφρική, Άρης (πλανήτης), Λούντβιχ βαν Μπετόβεν, Πρώτος αριθμός, Ιράκ, Γαλλική Επανάσταση, Άλγεβρα, Ηλιακό σύστημα, Ατλαντικός Ωκεανός, Ελέφαντας, Εμβόλιο, Βους ο ταύρος, Ασθένεια, Χωριό, Ευρωπαϊκή Ένωση, Μεσαίωνας, Βόρεια Αμερική, Ισπανία, Παρίσι, Μέγα Σινικό Τείχος, Χρήμα, Κάρολος Δαρβίνος, Καιρός, Χαρτί, Κάιρο, Δούναβης, Άλογο, Ταχύτητα του φωτός, Γραφή, Ψάρι, Κομφούκιος, Καρδιά, Αίμα, Φάλαινα, Αργεντινή, Βραζιλία, Αστρονομία, Αριστοτέλης, Β΄ Παγκόσμιος Πόλεμος, Πλοίο, Γαλιλαίος Γαλιλέι, Μιχαήλ Άγγελος, Χαλκός, Ινδονησία, Μαύρη Θάλασσα, Ηλεκτρόνιο, Νικόλαος Κοπέρνικος, Ισαάκ Νεύτων, Γέφυρα, Βαγδάτη, Ηλεκτρική μπαταρία, Έβερεστ, Δρόμος, Ειρήνη, Ενέργεια, Φιλοσοφία, Ποίηση, Γλυπτική, Πλάτων, Ήλιος, Πόλη, Υδρογόνο, Ισραήλ, Λονδίνο, Χριστόφορος Κολόμβος, Σύμπαν, Μεξικό, Άτομο, Κώδικας Μορς, Μήλο, Κλίμα, Αλάτι, Τιτανικός, Ελλάδα

## he - Hebrew

Cleaned size: ~1.81M characters (`data/lm/he.txt`).

- Wikipedia (he.wikipedia.org), 100 articles, CC BY-SA 4.0: מוזיקה, אלכסנדר הגדול, ברלין, ויליאם שייקספיר, אמזונאס, הרי האלפים, גשם, אנטארקטיקה, אי, שעון, ויקינגים, סרטן (מחלה), קרל הגדול, ג'ינגיס חאן, חיל ים, רנסאנס, גלגל, האוקיינוס ההודי, כבש הבית, הימלאיה, מערכת השמש, מאדים, מצרים, גרמניה, עיראק, אלגברה, ריקוד, ניו יורק, פיל, לודוויג ואן בטהובן, מחלה, נפוליאון בונפרטה, המהפכה הצרפתית, האוקיינוס האטלנטי, חיסון, בקר הבית, כפר, רוח, מספר ראשוני, אפריקה, ימי הביניים, אמריקה הצפונית, צ'ארלס דרווין, סוס הבית, מהירות האור, ספרד, האיחוד האירופי, קהיר, אוורסט, דם, דג, נייר, קונפוציוס, החומה הגדולה של סין, דנובה, מזג אוויר, לב, כתיבה, כסף (אמצעי תשלום), פריז, אייזק ניוטון, מלחמת העולם השנייה, אריסטו, גלילאו גליליי, ניקולאוס קופרניקוס, אסטרונומיה, היקום, ברזיל, ארגנטינה, אלקטרון, אינדונזיה, בגדאד, נחושת, אונייה, כביש, מיכלאנג'לו, סוללה חשמלית, גשר, שלום, הים השחור, פיסול, פילוסופיה, שירה, מימן, אפלטון, כריסטופר קולומבוס, אנרגיה, אטום, יוון, לונדון, מקסיקו, עיר, אקלים, קוד מורס, מלח בישול, אופניים, טיטניק, תפוח, ישראל, השמש

## ar - Arabic

Cleaned size: ~2.90M characters (`data/lm/ar.txt`).

- Wikipedia (ar.wikipedia.org), 100 articles, CC BY-SA 4.0: برلين, جنكيز خان, المحيط الهندي, وليم شكسبير, نهر الأمازون, القارة القطبية الجنوبية, الإسكندر الأكبر, الألب, هملايا, عصر النهضة, جزيرة, فايكنج, قوات بحرية, سرطان, خروف, مطر, ساعة (آلة), شارلمان, موسيقى, عجلة, الجبر, ألمانيا, نيويورك, العراق, المريخ, المجموعة الشمسية, قرية, لودفيج فان بيتهوفن, نابليون بونابرت, بقر, الثورة الفرنسية, عدد أولي, فيل, مرض, رقص, ريح, مصر, لقاح, إفريقيا, المحيط الأطلسي, الاتحاد الأوروبي, إسبانيا, القاهرة, باريس, فرس, ورق, دانوب, أمريكا الشمالية, سور الصين العظيم, سمك, دم, قلب, كونفوشيوس, تشارلز داروين, العصور الوسطى, حوت, سرعة الضوء, كتابة, مال, طقس, بغداد, علم الفلك, الحرب العالمية الثانية, أرسطو, غاليليو غاليلي, البرازيل, إلكترون, الأرجنتين, سفينة, إندونيسيا, نحاس, بطارية, إسحاق نيوتن, ميكيلانجيلو, البحر الأسود, جبل إفرست, جسر, نيكولاس كوبرنيكوس, سلام, طريق, شعر (أدب), إسرائيل, كريستوفر كولومبوس, مدينة, الشمس, اليونان, فلسفة, ذرة, هيدروجين, المكسيك, أفلاطون, لندن, طاقة, فضاء كوني, آر إم إس تيتانيك, مناخ, نحت, ترميز مورس, ملح الطعام, تفاح

## fa - Persian

Cleaned size: ~2.77M characters (`data/lm/fa.txt`).

- Wikipedia (fa.wikipedia.org), 120 articles, CC BY-SA 4.0: اسکندر مقدونی, موسیقی, چنگیز خان, جنوبگان, گوسفند, رنسانس, سرطان, جزیره, باران, اقیانوس هند, آلپ, برلین, شارلمانی, هیمالیا, چرخ, ساعت, رود آمازون, ویلیام شکسپیر, وایکینگ‌ها, نیروی دریایی, عراق, رقص, آلمان, بیماری, مریخ, مصر, عدد اول, اقیانوس اطلس, روستا, گاو, نیویورک, فیل, واکسن, انقلاب فرانسه, آفریقا, باد, ناپلئون بناپارت, جبر, لودویگ فان بتهوون, منظومه شمسی, اتحادیه اروپا, اسب, کنفوسیوس, اسپانیا, دانوب, پول, ماهی, قلب, قاهره, پاریس, چارلز داروین, سرعت نور, قرون وسطی, آمریکای شمالی, نهنگ, کاغذ, دیوار بزرگ چین, نوشتن, خون, هوا, آیزاک نیوتن, اخترشناسی, ارسطو, الکترون, برزیل, آرژانتین, بغداد, اندونزی, نیکلاس کوپرنیک, پل, مس, میکل‌آنژ, کوه اورست, دریای سیاه, کشتی (شناور), گالیلئو گالیله, باتری, راه, صلح, جنگ جهانی دوم, هیدروژن, کریستف کلمب, فلسفه, مجسمه‌سازی, شعر, اسرائیل, افلاطون, لندن, یونان, مکزیک, شهر, نمک, کد مورس, اتم, آرام‌اس تایتانیک, انرژی, گیتی, اقلیم, خورشید, سیب, توماس ادیسون, تهران, بلغارستان, کربن, اسلام, لهستان, اروپا, الفبا, مسیحیت, خدا, گرگ, رز, دنباله‌دار, سئول, یهودیت, خانواده, دوچرخه, نظریه نسبیت, کره (کشور), فرود بر ماه

## de - German

Cleaned size: ~4.57M characters (`data/lm/de.txt`).

- Project Gutenberg #5323: *Effi Briest*, Theodor Fontane. https://gutenberg.pglaf.org/5/3/2/5323/5323-0.txt - public domain
- Project Gutenberg #53628: *Der Stechlin*, Theodor Fontane. https://gutenberg.pglaf.org/5/3/6/2/53628/53628-0.txt - public domain
- Project Gutenberg #46184: *Frau Jenny Treibel*, Theodor Fontane. https://gutenberg.pglaf.org/4/6/1/8/46184/46184-0.txt - public domain
- Project Gutenberg #75277: *Kriegsgefangen*, Theodor Fontane. https://gutenberg.pglaf.org/7/5/2/7/75277/75277-0.txt - public domain
- Project Gutenberg #74008: *Der Schimmelreiter*, Theodor Storm. https://gutenberg.pglaf.org/7/4/0/0/74008/74008-0.txt - public domain
- Project Gutenberg #34811: *Buddenbrooks*, Thomas Mann (d. 1955; PD in EU since 2026). https://gutenberg.pglaf.org/3/4/8/1/34811/34811-0.txt - public domain
- Project Gutenberg #2229: *Faust. Der Tragödie erster Teil*, Johann Wolfgang von Goethe. https://gutenberg.pglaf.org/2/2/2/2229/2229-0.txt - public domain
- Project Gutenberg #22367: *Die Verwandlung*, Franz Kafka. https://gutenberg.pglaf.org/2/2/3/6/22367/22367-8.txt (ISO-8859-1) - public domain
- Project Gutenberg #69327: *Der Prozess*, Franz Kafka. https://gutenberg.pglaf.org/6/9/3/2/69327/69327-0.txt - public domain

## es - Spanish

Cleaned size: ~3.46M characters (`data/lm/es.txt`).

- Project Gutenberg #79346: *Vergara*, Benito Pérez Galdós. https://gutenberg.pglaf.org/7/9/3/4/79346/79346-0.txt - public domain
- Project Gutenberg #73322: *Nazarín*, Benito Pérez Galdós. https://gutenberg.pglaf.org/7/3/3/2/73322/73322-0.txt - public domain
- Project Gutenberg #74881: *Zumalacárregui*, Benito Pérez Galdós. https://gutenberg.pglaf.org/7/4/8/8/74881/74881-0.txt - public domain
- Project Gutenberg #71250: *El Grande Oriente*, Benito Pérez Galdós. https://gutenberg.pglaf.org/7/1/2/5/71250/71250-0.txt - public domain
- Project Gutenberg #69089: *Doña Perfecta*, Benito Pérez Galdós. https://gutenberg.pglaf.org/6/9/0/8/69089/69089-0.txt - public domain
- Project Gutenberg #71469: *El cisne de Vilamorta*, Emilia Pardo Bazán. https://gutenberg.pglaf.org/7/1/4/6/71469/71469-0.txt - public domain
- Project Gutenberg #75814: *En tranvía*, Emilia Pardo Bazán. https://gutenberg.pglaf.org/7/5/8/1/75814/75814-0.txt - public domain
- Project Gutenberg #79315: *El Caballero de la Virgen*, Vicente Blasco Ibáñez. https://gutenberg.pglaf.org/7/9/3/1/79315/79315-0.txt - public domain
- Project Gutenberg #17223: *Pepita Jiménez*, Juan Valera. https://gutenberg.pglaf.org/1/7/2/2/17223/17223-0.txt - public domain

## pl - Polish

Cleaned size: ~2.57M characters (`data/lm/pl.txt`).

- Project Gutenberg #34079: *Tajemnica Baskerville'ów*, Arthur Conan Doyle, tr. Eugenia Żmijewska. https://gutenberg.pglaf.org/3/4/0/7/34079/34079-0.txt - public domain
- Project Gutenberg #31536: *Pan Tadeusz (Tom pierwszy)*, Adam Mickiewicz. https://gutenberg.pglaf.org/3/1/5/3/31536/31536-0.txt - public domain
- Project Gutenberg #34635: *Menażerya ludzka*, Gabriela Zapolska. https://gutenberg.pglaf.org/3/4/6/3/34635/34635-0.txt - public domain
- Project Gutenberg #38459: *Bez przewodnika*, Cecylia Niewiadomska. https://gutenberg.pglaf.org/3/8/4/5/38459/38459-0.txt - public domain
- Project Gutenberg #8119: *Sklepy cynamonowe*, Bruno Schulz. https://gutenberg.pglaf.org/8/1/1/8119/8119-0.txt - public domain
- Project Gutenberg #35301: *Łąka*, Bolesław Leśmian. https://gutenberg.pglaf.org/3/5/3/0/35301/35301-0.txt - public domain
- Wikipedia (pl.wikipedia.org), 50 articles, CC BY-SA 4.0: Berlin, Deszcz, Muzyka, Ocean Indyjski, Wyspa, Wikingowie, Zegar, Amazonka, Antarktyda, Alpy, Aleksander Macedoński, William Shakespeare, Czyngis-chan, Karol Wielki, Himalaje, Owca domowa, Koło (technika), Nowotwór złośliwy, Marynarka wojenna, Renesans, Algebra, Choroba, Liczby pierwsze, Ludwig van Beethoven, Mars, Napoleon Bonaparte, Ocean Atlantycki, Taniec, Układ Słoneczny, Wiatr, Wieś, Nowy Jork, Irak, Rewolucja francuska, Niemcy, Szczepionka, Słoniowate, Afryka, Egipt, Bydło domowe, Hiszpania, Unia Europejska, Średniowiecze, Kair, Papier, Pieniądz, Charles Darwin, Konfucjusz, Paryż, Krew

## sv - Swedish

Cleaned size: ~2.22M characters (`data/lm/sv.txt`).

- Project Gutenberg #57052: *Röda rummet*, August Strindberg. https://gutenberg.pglaf.org/5/7/0/5/57052/57052-8.txt (ISO-8859-1) - public domain
- Project Gutenberg #30078: *Hemsöborna*, August Strindberg. https://gutenberg.pglaf.org/3/0/0/7/30078/30078-0.txt - public domain
- Project Gutenberg #48052: *I havsbandet*, August Strindberg. https://gutenberg.pglaf.org/4/8/0/5/48052/48052-0.txt - public domain
- Project Gutenberg #31047: *Tjensteqvinnans son*, August Strindberg. https://gutenberg.pglaf.org/3/1/0/4/31047/31047-0.txt - public domain
- Project Gutenberg #29935: *Inferno*, August Strindberg. https://gutenberg.pglaf.org/2/9/9/3/29935/29935-0.txt - public domain
- Project Gutenberg #51440: *Valda berättelser*, Selma Lagerlöf. https://gutenberg.pglaf.org/5/1/4/4/51440/51440-0.txt - public domain
- Project Gutenberg #46538: *Familjen i dalen*, Emilie Flygare-Carlén. https://gutenberg.pglaf.org/4/6/5/3/46538/46538-0.txt - public domain

## ko - Korean

Cleaned size: ~1.95M characters (`data/lm/ko.txt`).

- Wikipedia (ko.wikipedia.org), 160 articles, CC BY-SA 4.0: 칭기즈 칸, 바이킹, 르네상스, 섬, 양, 비 (날씨), 남극, 윌리엄 셰익스피어, 알렉산드로스 대왕, 알프스산맥, 인도양, 암, 히말라야산맥, 아마존강, 카롤루스 대제, 해군, 시계, 베를린, 음악, 바퀴, 대수학, 화성, 루트비히 판 베토벤, 소수 (수론), 아프리카, 이라크, 이집트, 코끼리, 백신, 뉴욕, 소, 나폴레옹 보나파르트, 프랑스 혁명, 독일, 대서양, 태양계, 바람, 춤, 질병, 촌락, 물고기, 찰스 다윈, 다뉴브강, 유럽 연합, 심장, 혈액, 파리 (프랑스), 말 (동물), 스페인, 돈, 북아메리카, 빛의 속력, 종이, 만리장성, 카이로, 공자, 중세, 쓰기, 기상, 웨일, 천문학, 아르헨티나, 아리스토텔레스, 아이작 뉴턴, 갈릴레오 갈릴레이, 미켈란젤로 부오나로티, 브라질, 전자, 인도네시아, 제2차 세계 대전, 니콜라우스 코페르니쿠스, 바그다드, 에베레스트산, 전지, 흑해, 구리, 교량, 도로, 선박, 평화, 원자, 그리스, 플라톤, 시 (문학), 수소, 에너지, 태양, 멕시코, 이스라엘, 크리스토퍼 콜럼버스, 런던, 우주, 기후, RMS 타이타닉, 소금, 모스 부호, 도시, 사과, 철학, 조각, 서울특별시, 한국, 유럽, 혜성, 회색늑대, 기독교, 장미, 이슬람교, 불가리아, 폴란드, 유대교, 테헤란, 상대성이론, 하느님, 음소문자, 자전거, 토머스 에디슨, 탄소, 가족, 달 착륙, 불교, 요한 제바스티안 바흐, 맥주, 금성, 나일강, 제1차 세계 대전, 베이징시, 바르샤바, 시간, 냉전, 고대 그리스, 알렉산드르 푸시킨, 인터넷, 러시아, 산업 혁명, 지진, 어린이, 전보, 꿀벌류, 사우디아라비아, 수학, 미국, 지리학, 알베르트 아인슈타인, 연극, 프레데리크 쇼팽, 스웨덴, 불, 항성, 곰, 마드리드, 대학, 포도주, 대양, 표도르 도스토옙스키, 산소, 달, 토성, 철, 경제

## ja - Japanese (katakana)

Cleaned size: ~2.47M characters (`data/lm/ja.txt`).

- Aozora Bunko: *こころ*, 夏目漱石 Natsume Sōseki. https://www.aozora.gr.jp/cards/000148/files/773_ruby_5968.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *吾輩は猫である*, 夏目漱石. https://www.aozora.gr.jp/cards/000148/files/789_ruby_5639.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *坊っちゃん*, 夏目漱石. https://www.aozora.gr.jp/cards/000148/files/752_ruby_2438.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *三四郎*, 夏目漱石. https://www.aozora.gr.jp/cards/000148/files/794_ruby_4237.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *それから*, 夏目漱石. https://www.aozora.gr.jp/cards/000148/files/56143_ruby_50824.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *羅生門*, 芥川竜之介 Akutagawa Ryūnosuke. https://www.aozora.gr.jp/cards/000879/files/127_ruby_150.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *蜘蛛の糸*, 芥川竜之介. https://www.aozora.gr.jp/cards/000879/files/92_ruby_164.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *銀河鉄道の夜*, 宮沢賢治 Miyazawa Kenji. https://www.aozora.gr.jp/cards/000081/files/456_ruby_145.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *走れメロス*, 太宰治 Dazai Osamu. https://www.aozora.gr.jp/cards/000035/files/1567_ruby_4948.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *人間失格*, 太宰治. https://www.aozora.gr.jp/cards/000035/files/301_ruby_5915.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Aozora Bunko: *百物語*, 森鴎外 Mori Ōgai. https://www.aozora.gr.jp/cards/000129/files/676_ruby_23235.zip - public domain (ruby readings 《》 used in place of the annotated kanji, then pykakasi)
- Wikipedia (ja.wikipedia.org), 60 articles, CC BY-SA 4.0: 音楽, 島, 南極大陸, ウィリアム・シェイクスピア, 車輪, 時計, アレクサンドロス3世, インド洋, ヒツジ, チンギス・カン, ヒマラヤ山脈, 雨, ルネサンス, 悪性腫瘍, カール大帝, アルプス山脈, 海軍, アマゾン川, ヴァイキング, ベルリン, エジプト, イラク, 代数学, 太陽系, 風, 火星, アフリカ, 素数, 大西洋, ナポレオン・ボナパルト, 病気, ルートヴィヒ・ヴァン・ベートーヴェン, ウシ, ワクチン, ゾウ, 村落, ダンス, ニューヨーク, フランス革命, ドイツ, パリ, 魚類, 光速, 北アメリカ, 孔子, 天気, ウマ, 紙, 貨幣, チャールズ・ダーウィン, 中世, クジラ, 血液, ドナウ川, 万里の長城, カイロ, 筆記, スペイン, 欧州連合, 心臓
- Output is katakana only (plus ー 、。 and spaces): kanji are converted with pykakasi readings (dictionary readings; some are wrong, e.g. on'yomi for kun'yomi), Latin letters and digits dropped.

## zh - Chinese (simplified)

Cleaned size: ~271k characters (`data/lm/zh.txt`).

- Wikipedia (zh.wikipedia.org), 26 articles, CC BY-SA 4.0: 南极洲, 海军, 亚马逊河, 綿羊, 時鐘, 文艺复兴, 柏林, 成吉思汗, 癌症, 威廉·莎士比亚, 雨, 喜马拉雅山脉, 維京人, 輪, 亚历山大大帝, 阿尔卑斯山, 查理曼, 印度洋, 音乐, 島嶼, 家牛, 風, 代数, 法国大革命, 火星, 拿破仑一世
- Only for the digit model of the Chinese telegraph code; Wikipedia's zh-cn variant conversion gives simplified characters.

## Held-out split and the acceptance texts

`build-pack` trains each model on the first 90 % of `data/lm/<lang>.txt` (cut at a line break; `morse_eval::split_corpus`); the last 10 % is never trained on. `datasets/m7-heldout.json` holds 12 short word runs per language taken from that held-out part (`morse-langs --write-dataset`), for the acceptance test `crates/morse-eval/tests/acceptance_m7.rs`. Excerpts from Wikipedia articles are CC BY-SA 4.0 (attribution: the article lists above); the rest is public domain.

## Packs

| pack | table | source corpus | bytes |
|---|---|---|---|
| ar | arabic | data/lm/ar.txt | 72556 |
| bg | cyrillic-bg | data/lm/bg.txt | 63023 |
| de | latin-de | data/lm/de.txt | 53888 |
| el | greek | data/lm/el.txt | 49380 |
| es | latin-es | data/lm/es.txt | 36959 |
| fa | persian | data/lm/fa.txt | 66403 |
| he | hebrew | data/lm/he.txt | 57819 |
| ja | wabun | data/lm/ja.txt | 233264 |
| ko | skats | data/lm/ko.txt | 70444 |
| pl | latin-pl | data/lm/pl.txt | 73833 |
| ru | cyrillic-ru | data/lm/ru.txt | 66920 |
| sv | latin-sv | data/lm/sv.txt | 54252 |
| uk | cyrillic-uk | data/lm/uk.txt | 71645 |
| zh | ctc | data/lm/zh.txt | 47623 |

# Code packs (M11)

Sources: `packs/src/*.toml`, built by `cargo run --release -p morse-eval --bin build-codes` into `crates/morse-decoder/assets/codes/*.mcp` (compiled into the decoder). All meanings are written for morse-rs in plain English; the codes themselves, their assigned meanings and the call sign allocation are facts taken from public, official listings. No list was copied from a copyrighted compilation.

| pack | content | source |
|---|---|---|
| `ham-q` | 46 amateur Q codes, statement and `?` question forms (90 tokens) | ITU Radio Regulations, Appendix 14 (Q code series QRA–QUZ), as used on the amateur bands; `QNI` from amateur net practice |
| `ham-abbr` | 99 CW abbreviations, procedure signals and prosigns (`TNX FB OM YL 73 88 ES HR UR RST`, `+`=AR, `=`=BT, `<KN> <SK> <BK> <HH>`, ...) | general knowledge of CW operating practice (common usage, facts) |
| `callsign` | call sign shape patterns (incl. `/P`, `EA8/…`); 310 ITU call sign series → country; 70 amateur prefixes for entities inside a series (KH6, EA8, GM, HB0, UA9, …) | ITU Radio Regulations Appendix 42 (allocation of international call sign series), as tabulated in Wikipedia "ITU prefix" (https://en.wikipedia.org/wiki/ITU_prefix, read 2026-12-01; the allocation is a fact, the table was re-typed, not copied); amateur prefixes from general knowledge |
| `contest` | reports (`5NN`, `599`, RST pattern), cut numbers kept as sent (T/O=0 A=1 U=2 V=3 E=5 B/G=7 D=8 N=9), serial/zone pattern, `5NNA4` run-together form, Field Day classes, Sweepstakes precedences, US states, Canadian provinces, ARRL/RAC sections, Maidenhead locators | exchange formats from the public rules of CQ WW DX, CQ WPX, ARRL DX, ARRL Field Day and ARRL Sweepstakes; section and state lists from general knowledge (facts) |
| `maritime` | SOS (`<SOS>` and letters), CQD, MAYDAY, XXX, PAN, TTT, SECURITE, CP/AA/AB/WA/WB, maritime Q codes incl. QRD QRU QTH QTI QTJ QTO QTP QUM, SINPO pattern | ITU Radio Regulations (Appendix 14, Article 33 distress/urgency/safety) and historic maritime usage |
| `aviation` | aeronautical Q codes: QNH QFE QNE QFF QDM QDR QUJ QTE QGH QBI QBA QBB QAM QAH QAL QFU QGE QNY QTF QTP | ICAO Doc 8400 abbreviations / ITU Q code usage |
| `z-codes` | Z codes, public subset: ZAL ZAP ZBK ZBM ZBW ZBZ ZLD ZSF ZUJ | ACP 131 (unclassified) and Cable and Wireless commercial Z codes as tabulated in Wikipedia "Z code" (https://en.wikipedia.org/wiki/Z_code, read 2026-12-01); only codes whose meaning is published openly; meanings re-worded |
| `ru-shch` | Russian Щ-codes: the `ham-q` tokens transliterated through the shared Morse codes of the `cyrillic-ru` table (Q→Щ, R→Р, Z→З, …), e.g. `ЩРЗ?` = QRZ? | derived at build time from `ham-q` (`[derive]` in the source) |

The larger ACP 131 Z code list could not be fetched (the public mirror of ACP 131(E) did not resolve), so `z-codes` stays a small subset.
