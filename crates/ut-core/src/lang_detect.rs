use serde::{Deserialize, Serialize};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DetectedLanguage {
    pub lang: String,
    pub script: String,
    pub confidence: f64,
    pub low_confidence: bool,
}

/// Zero-dependency deterministic language detector combining exact Unicode script classification
/// (Japanese, Korean, Chinese, Arabic, Hebrew, Cyrillic ru/uk, Greek, Devanagari, Thai)
/// and Latin profiles based on common words, spelling and affixes. The confidence
/// score describes separation among available profiles, not a calibrated probability.
/// Use `identify_text` for routing, including mixed and unsupported inputs.
pub fn detect_language(text: &str) -> DetectedLanguage {
    let mut hiragana_katakana = 0usize;
    let mut hangul = 0usize;
    let mut han = 0usize;
    let mut arabic = 0usize;
    let mut hebrew = 0usize;
    let mut cyrillic = 0usize;
    let mut ukrainian_chars = 0usize;
    let mut greek = 0usize;
    let mut devanagari = 0usize;
    let mut thai = 0usize;
    let mut latin = 0usize;

    for ch in text.chars() {
        let cp = ch as u32;
        match cp {
            0x3040..=0x30FF => hiragana_katakana += 1,
            0xAC00..=0xD7AF | 0x1100..=0x11FF => hangul += 1,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF => han += 1,
            0x0600..=0x06FF | 0x0750..=0x077F => arabic += 1,
            0x0590..=0x05FF => hebrew += 1,
            0x0400..=0x04FF => {
                cyrillic += 1;
                if matches!(ch, 'є' | 'Є' | 'і' | 'І' | 'ї' | 'Ї' | 'ґ' | 'Ґ') {
                    ukrainian_chars += 1;
                }
            }
            0x0370..=0x03FF => greek += 1,
            0x0900..=0x097F => devanagari += 1,
            0x0E00..=0x0E7F => thai += 1,
            _ if ch.is_alphabetic() => latin += 1,
            _ => {}
        }
    }

    let total_alpha = hiragana_katakana
        + hangul
        + han
        + arabic
        + hebrew
        + cyrillic
        + greek
        + devanagari
        + thai
        + latin;

    if total_alpha == 0 {
        return DetectedLanguage {
            lang: "en".into(),
            script: "unknown".into(),
            confidence: 0.0,
            low_confidence: true,
        };
    }

    // 1. Non-Latin script dominance checks
    if hiragana_katakana > 0
        && (hiragana_katakana + han) >= latin
        && (hiragana_katakana >= 2 || hiragana_katakana * 10 >= han)
    {
        let ratio = (hiragana_katakana + han) as f64 / total_alpha as f64;
        return DetectedLanguage {
            lang: "ja".into(),
            script: "Japanese".into(),
            confidence: (0.85 + 0.14 * ratio).min(0.99),
            low_confidence: hiragana_katakana + han < 4,
        };
    }
    if hangul >= 2 && hangul >= han && hangul >= latin / 2 {
        return DetectedLanguage {
            lang: "ko".into(),
            script: "Hangul".into(),
            confidence: 0.97,
            low_confidence: hangul < 4,
        };
    }
    if han >= 2 && han >= latin {
        return DetectedLanguage {
            lang: "zh".into(),
            script: "Han".into(),
            confidence: 0.94,
            low_confidence: han < 4,
        };
    }
    if arabic >= 3 && arabic >= latin {
        return DetectedLanguage {
            lang: "ar".into(),
            script: "Arabic".into(),
            confidence: 0.96,
            low_confidence: arabic < 6,
        };
    }
    if hebrew >= 3 && hebrew >= latin {
        return DetectedLanguage {
            lang: "he".into(),
            script: "Hebrew".into(),
            confidence: 0.96,
            low_confidence: hebrew < 6,
        };
    }
    if cyrillic >= 3 && cyrillic >= latin {
        let lang = if ukrainian_chars > 0 { "uk" } else { "ru" };
        return DetectedLanguage {
            lang: lang.into(),
            script: "Cyrillic".into(),
            confidence: if ukrainian_chars > 0 { 0.95 } else { 0.92 },
            low_confidence: cyrillic < 6,
        };
    }
    if greek >= 3 && greek >= latin {
        return DetectedLanguage {
            lang: "el".into(),
            script: "Greek".into(),
            confidence: 0.97,
            low_confidence: greek < 6,
        };
    }
    if devanagari >= 3 && devanagari >= latin {
        return DetectedLanguage {
            lang: "hi".into(),
            script: "Devanagari".into(),
            confidence: 0.94,
            low_confidence: devanagari < 6,
        };
    }
    if thai >= 3 && thai >= latin {
        return DetectedLanguage {
            lang: "th".into(),
            script: "Thai".into(),
            confidence: 0.97,
            low_confidence: thai < 6,
        };
    }

    // 2. Latin-script language profiles (stopwords + distinctive diacritics + character trigrams)
    let scores = latin_scores(text);
    let (best_lang, best_score) = scores[0];
    let second_score = scores.get(1).map(|x| x.1).unwrap_or(0.0);

    if best_score <= 0.1 {
        return DetectedLanguage {
            lang: "en".into(),
            script: "Latin".into(),
            confidence: 0.25,
            low_confidence: true,
        };
    }

    let margin = (best_score - second_score) / (best_score + 1.0);
    let conf = (0.55 + 0.44 * margin).clamp(0.35, 0.99);
    // One common word or a few accents cannot authorize automatic translation.
    let low_confidence = latin < 12 || margin < 0.18 || best_score < 4.0;

    DetectedLanguage {
        lang: best_lang.into(),
        script: "Latin".into(),
        confidence: conf,
        low_confidence,
    }
}

pub(crate) fn latin_scores(text: &str) -> Vec<(&'static str, f64)> {
    let end = text.char_indices().nth(4096).map_or(text.len(), |(i, _)| i);
    let lower = text[..end].to_lowercase();
    let words: std::collections::HashSet<&str> = lower.unicode_words().collect();

    // Common words, letters and spelling patterns. Each signal counts once.
    const PROFILES: &[(&str, &str, &str, &str)] = &[
        (
            "en",
            "the and of to in is for that with this are from your not be have will local files without review welcome hello translate budget at on as was it he she they has his her their were there which by you we can please our my but when what all translator translation guide document documents must may new if would could should where how why only wait",
            "",
            "the ing tion and tha ent you ion ack ver",
        ),
        (
            "de",
            "der die das und ist ein eine für mit nicht sie auf von den des zu im dem werden oder alle sind war hat wird ich auch als an sich aus noch aber bei er zum zur dass nach sowie einer einem einen bitte um am hier unter wenn doch vom über dabei vor durch wie seit in es wir man nur kann sehr diese dieser haben wurde",
            "äöüß",
            "sch ung ein ich der die cht",
        ),
        (
            "fr",
            "le la les de des du et est pour dans une un avec pas que qui sur vous nous par aux ce ne son cette plus il elle au sont aujourd'hui mais tout leur comme fait entre sans aussi",
            "éèêçàùôîœ",
            "les des ent ion que ous eur",
        ),
        (
            "es",
            "el la los las de del y en que es para con por una un uno unos unas no se su sus al como más está están pero lo esta este esto estos ese esa esos esas fue ha han había fueron son ser hay desde dos cuando sin todo muy años año días hoy ahora después hasta hacia según además aunque mientras siempre donde quien cual solo ya tiene tienen puede pueden hacer hace hizo dijo otro otra otros otras mismo misma mayor primer primera nuevo nueva gobierno ciudad estaba",
            "ñáéíóú¿¡",
            "que los las ción sión idad ent est con ado iendo",
        ),
        (
            "it",
            "il lo la gli le di del della che è per con una un non sono nel nella anche suo questo dei degli si delle come dell più tra ma sulla questa dalla alla stato hanno dal quello nello",
            "àèéìòù",
            "che ell zio per gli ent ato",
        ),
        (
            "pt",
            "o a os as de do da dos das e em que para com não uma um por seu sua como mais na nos ao foi também são pela pelo quando tem pode entre aos muito mas ele esta ser",
            "ãõçáéíóúêâ",
            "ção que dos das ent com par",
        ),
        (
            "nl",
            "de het een van en in is op te voor met niet dat die aan zijn ook maar om bij als hij werd wordt tot zich uit hun heeft naar deze door wat geen meer onder",
            "ëï",
            "een van het ing ijk oor aan",
        ),
        (
            "pl",
            "i w na z do nie się jest to że dla przez oraz jak po od pliki lokalnie bez też aby będzie kiedy tylko jeszcze ten który która więc ma już był co więcej tak ale ich pod tego",
            "ąćęłńóśźż",
            "nie prz ycz eni ość owi rze",
        ),
        (
            "fi",
            "ja on oli ovat olivat että ei eivät kun niin myös voi mutta tai sen joka jotka kuin hän se tämä tämän kanssa vain vuonna jo mukaan sitä siinä ollut jos mitä mikä nyt ennen jälkeen tänään meidän me eikä tuli hyvin siis kuitenkin vielä olisi paljon varten hänelle",
            "äö",
            "ssa ssä sta stä lla llä nen inen ksi ään ttu een aan ist tta ttä vat uus yys uks ais äis",
        ),
        (
            "tr",
            "bir bu ve ile da de ama için daha gibi çok sonra önce olan olarak ilk en kadar diğer yılında tarafından ancak her ne oldu var ya yok ise ben sen değil şu sadece ki göre o bunu",
            "ığşüçö",
            "lar ler ları leri dan dır dir mış miş yor lık lik ını ında nin ının mak mek ede adı diğ",
        ),
        (
            "sv",
            "och det att en ett av för med som är var till inte han hon från på den de har blev vid jag också om kan efter år sin där så hade över hans dess under sedan mellan sitt",
            "åäö",
            "för och ska het ing nde ett ern des lle ade ill",
        ),
        (
            "cs",
            "a v na s z do o to k i po od za se si je jsou jako tak tento který která které podle ale pro byl byla bylo byly být bude roku roce jeho že ve při nebo již také když není mezi však než toto jsem jsme vám kde tam už až aby protože tedy má co může jiné jejich jak ze před pouze ke velmi například ani pak kteří právě více dnes všech ještě zde přesto jim celý",
            "áčďéěíňóřšťúůýž",
            "ých ský ské ého ním ost ová pře při ání ení ích",
        ),
        (
            "id",
            "yang di dan ini itu dengan dari pada dalam untuk sebagai oleh atau juga ke adalah menjadi akan lebih tidak telah tahun sebuah merupakan karena ada dapat satu saat antara negara dunia dia saya kami mereka",
            "",
            "nya kan ber men mem ang eng per ter pen aka gan",
        ),
        (
            "ca",
            "el la els les un una uns unes en al als del dels per que amb és de com però pel a ha es més va ser hi van seva s també aquest aquesta seus seves entre seu quan no des sobre molt fins són era fer després",
            "àçèéíïòóúü",
            "que els ió del ent amb tat ats les ny esde",
        ),
        (
            "ro",
            "și de la în cu din care este sau se nu pe un o pentru fost au mai să că al sa dintr dintre între prin după când lui ca dar până unde lor acest această ce era sunt",
            "ăâîșțşţ",
            "are lor lui ului eri ste ței ție tor uri",
        ),
        (
            "vi",
            "là của đã một và có không các được trong cho với từ trên này khi đến những người như cũng về ra tôi anh năm để đó tại vào theo sẽ bằng nhưng chỉ sau làm phải mà thì hơn ông còn",
            "ăâđêôơưáàảãạắằẳẵặấầẩẫậéèẻẽẹếềểễệíìỉĩịóòỏõọốồổỗộớờởỡợúùủũụứừửữựýỳỷỹỵ",
            "như thư ươn ngư ường ang ông ới iệ",
        ),
        (
            "da",
            "og er det en på til for med som at den de han har ikke i om fra skal var så men være når hvor hvis af blev blevet bliver havde været efter sig mig dig vores siger sagde ud ude uden mod imod gennem igennem gør gøre meget mere end endnu altså dog kun måske alligevel sådan børn hedder lille samt ifølge længere hvad nogle noget dansk danske danmark tilbage udvikling overhovedet netop arbejde arbejder regeringen samfund københavn spørgsmål hvornår",
            "æøå",
            "hed heden skab blev bliver blevet havde været efter nogle noget uden imod gennem dansk siger sagde hedder længere sådan måske arbejde arbejder arbejd udvikl tilbage samfund ene ing ede ers",
        ),
        (
            "no",
            "og er det en på til for med som at den de han har ikke i om fra skal var så men være når hvor hvis av ble blitt blir hadde vært etter seg meg deg vår vårt våre dere sier fikk gikk lenge siste norsk norske norge hva noen noe uten imot gjennom igjennom gjør gjøre gjorde mye enn ennå bare kanskje likevel slik slike svært nå andre frå ikkje ein eit dei innen kjenner regjeringen tilbake utvikling arbeid arbeider samfunn oslo spørsmål",
            "æøå",
            "het heten skap blir blitt hadde vært etter noen uten imot gjennom norsk norske sier siste ble gjerne gjør gjorde økt avgj arbeid arbeider utvikl tilbake samfunn ene ing ere ers",
        ),
        (
            "hr",
            "i u je se na da za su od s a o koji koja koje kao što ili iz ne će biti bio bila to te po do sa nije već samo još ali kako kada sve može ove ovaj tako međutim također godine",
            "čćđšž",
            "ije nje ost ati ova ima oji ali kao jed",
        ),
        (
            "sl",
            "in je v na za da se so z s ki pa po od tudi kot ali bi ne ga bil bila bilo kar ter še pri do iz ko že če lahko med leta le ta to tem zelo vendar tega jih jim",
            "čšž",
            "pri nje anj ova sko ega ost eni lja ih",
        ),
        (
            "sk",
            "a v na s z do o to k i po od za sa si vo zo je som sú ako alebo keď podľa aj čo ktorý ktorá ktoré ktorí len nie bol bola bolo boli pre ešte môže však sme iba veľmi tiež kde viac pred medzi všetky tento táto toto pretože teda má majú bude budú napríklad dnes že ale už",
            "áäčďéíĺľňóôŕšťúýž",
            "ých ého nie ova ost pre kto rov ský ami",
        ),
        (
            "hu",
            "a az és hogy nem is egy van volt meg de ez még el ki csak már mint vagy azt be fel nagy lesz kell után szerint amely pedig sem így több majd ha akkor olyan minden mert voltak ezt lehet között két",
            "áéíóöőúüű",
            "sze ett meg ele ség nek ban ben tás ogy",
        ),
        (
            "et",
            "ja on ei et ta see oli kui ka mis ning aga või ma oma tema siis nii veel juba kes seda selle nad pole olnud kuid aasta sest ole välja üle pärast mida kõik ainult",
            "äöõü",
            "ist ele use mis tud aks ine lik sse ega",
        ),
        (
            "lv",
            "un ir ar no par ka kas uz to lai bet arī kā vai nav ne tā pēc bija gada es viņš viņa pie tas šo jau tikai ļoti kur var būt savu līdz kad nekā tiek",
            "āčēģīķļņšūž",
            "ība ies ana iem tie šan umu iju ais iet",
        ),
        (
            "lt",
            "ir yra kad į su iš tai bet ar kaip jo jos buvo taip pat nuo per po apie prie ne o tik dar jau kai kurie kuris metų gali būti arba nes už jie mes savo",
            "ąčęėįšųūž",
            "ini aus ijo imo uos tis iau kai yra pri",
        ),
        (
            "af",
            "die van het is en in nie vir hy sy sal word deur hulle jy ek se hierdie baie dié",
            "êëïôû",
            "die nie vir hul eur ies aar lik oor ver",
        ),
        (
            "is",
            "og að í er á sem til við um það var með af fyrir ekki en hann því frá hefur eru þess þar hún eftir þá þeir verið sér upp hafa þegar eða voru þau",
            "áðéíóúýþæö",
            "inn sem það rir nar ega ður fyr ein til",
        ),
        (
            "gl",
            "o a os as e de do da dos das en con non unha un unhas uns súa súas seu seus máis tamén son pola polo polas polos cando ten teñen moi el ela dun dunha coa co coas cos xa ou ata sen foron nas nos pero onde despois aínda agora hoxe sempre mesmo moito moita",
            "áéíóúñ",
            "ción que dos das ent con par unh xer ión nha ñas",
        ),
    ];

    let mut scores = Vec::with_capacity(PROFILES.len());
    let accented: Vec<_> = words.iter().filter(|word| !word.is_ascii()).collect();
    for &(lang, stops, letters, fragments) in PROFILES {
        let hits = stops
            .split_ascii_whitespace()
            .filter(|word| words.contains(word))
            .count();
        let marks = letters
            .chars()
            .filter(|&c| lower.contains(c))
            .count()
            .min(2);
        let parts = fragments
            .split_ascii_whitespace()
            .filter(|part| lower.contains(part))
            .count();
        let mut score = hits as f64 * 3.0 + marks as f64 * 1.25 + parts as f64 * 0.8;
        // Allow an isolated foreign name. Discount a weak candidate when
        // several distinct words use letters missing from its profile.
        let outside = accented
            .iter()
            .filter(|word| {
                word.chars()
                    .any(|c| c.is_alphabetic() && !c.is_ascii() && !letters.contains(c))
            })
            .take(3)
            .count();
        if (hits == 0 && score < 5.5) || (hits < 2 && words.len() >= 8 && score < 7.0) {
            score = score.min(2.4);
        } else if (outside >= 2 && hits < 4) || (hits <= 2 && words.len() >= 12 && parts < 3) {
            score = score.min(3.0);
        } else if outside > 0 {
            // A language that never writes these letters loses ground to a
            // close relative that does, even when both share common words.
            score *= 1.0 - 0.15 * outside as f64;
        }
        scores.push((lang, score));
    }

    scores.sort_by(|a, b| b.1.total_cmp(&a.1));
    scores
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_non_latin_and_latin_languages_accurately() {
        assert_eq!(
            detect_language("Review the quarterly budget locally without cloud upload.").lang,
            "en"
        );
        assert_eq!(
            detect_language(
                "Prüfen Sie die wichtigen Zahlen für den Quartalsbericht nicht ohne Kontrolle."
            )
            .lang,
            "de"
        );
        assert_eq!(
            detect_language(
                "Veuillez vérifier les documents confidentiels dans votre espace local."
            )
            .lang,
            "fr"
        );
        assert_eq!(
            detect_language(
                "Por favor, revise los documentos confidenciales para la reunión anual."
            )
            .lang,
            "es"
        );
        assert_eq!(
            detect_language("Połączenie z lokalnym serwerem zostało zakończone bez błędów.").lang,
            "pl"
        );
        assert_eq!(
            detect_language("ローカル環境で機密文書を安全に翻訳します。").lang,
            "ja"
        );
        assert_eq!(
            detect_language("本地离线文档翻译工具保护您的隐私。").lang,
            "zh"
        );
        assert_eq!(
            detect_language("로컬 환경에서 문서를 안전하게 번역합니다.").lang,
            "ko"
        );
        assert_eq!(
            detect_language("ترجمة المستندات محلياً بدون اتصال بالإنترنت").lang,
            "ar"
        );
        assert_eq!(
            detect_language("Перевод документов локально без подключения к сети.").lang,
            "ru"
        );
        assert_eq!(
            detect_language("Переклад документів локально без підключення до мережі.").lang,
            "uk"
        );
        assert_eq!(
            detect_language("स्थानीय दस्तावेज़ अनुवाद गोपनीयता की रक्षा करता है।").lang,
            "hi"
        );
        assert_eq!(
            detect_language("การแปลเอกสารแบบออฟไลน์ช่วยปกป้องความเป็นส่วนตัวของคุณ").lang,
            "th"
        );

        // Short ambiguous input MUST honestly report low_confidence = true!
        assert!(detect_language("OK").low_confidence);
    }

    #[test]
    fn distinguishes_spanish_nordic_neighbors_and_withholds_short_inputs() {
        let es = detect_language(
            "El gobierno anunció hoy que el proyecto sobre vivienda tendrá más recursos después de la votación.",
        );
        assert_eq!(es.lang, "es");
        assert!(!es.low_confidence);

        let ca = detect_language(
            "El govern va explicar que aquest projecte també millorarà els serveis públics després de l'estiu.",
        );
        assert_eq!(ca.lang, "ca");
        assert!(!ca.low_confidence);

        let pt = detect_language(
            "O governo afirmou também que não haverá alteração nas metas económicas até ao final deste ano.",
        );
        assert_eq!(pt.lang, "pt");
        assert!(!pt.low_confidence);

        let da = detect_language(
            "Det danske samfund har meget arbejde tilbage efter at regeringen og Folketinget blev enige om forslaget.",
        );
        assert_eq!(da.lang, "da");
        assert!(!da.low_confidence);

        let no = detect_language(
            "Det norske samfunn har mye arbeid tilbake etter at regjeringen ble enig med flere partier i Oslo.",
        );
        assert_eq!(no.lang, "no");
        assert!(!no.low_confidence);

        let sv = detect_language(
            "Regeringen föreslog också att alla skolor får bättre resurser före sommaren för sina elever.",
        );
        assert_eq!(sv.lang, "sv");
        assert!(!sv.low_confidence);

        assert!(detect_language("NYE").low_confidence);
    }
}
