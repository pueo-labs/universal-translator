"""Stratified adversarial evaluation of open-set conformal language identification.

Runs offline ($0) against `translator detect <file> --conformal --code-switches --json`
and reports wrong confident labels, coverage (matches), and abstentions (`und`/OOD)
across length tiers, OCR damage, structured/opaque tokens, romanization, code-switching,
and out-of-offer / unrelated Latin-script languages.
"""

import argparse
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
INSTALLED = (
    HERE.parents[1] / "bin" / ("translator.exe" if os.name == "nt" else "translator")
)


def make_case(
    stratum,
    substratum,
    text,
    *,
    expected_lang=None,
    expected_statuses=None,
    expected_romanization=None,
    forbid_romanization=False,
    expect_ood=None,
    expect_min_switches=None,
    must_abstain=False,
    notes="",
):
    return {
        "stratum": stratum,
        "substratum": substratum,
        "text": text,
        "expected_lang": expected_lang,
        "expected_statuses": expected_statuses,
        "expected_romanization": expected_romanization,
        "forbid_romanization": forbid_romanization,
        "expect_ood": expect_ood,
        "expect_min_switches": expect_min_switches,
        "must_abstain": must_abstain,
        "notes": notes,
    }


def build_cases():
    cases = []

    # 1. Length tiers (<=12, 13..24, 25..60, >60 chars)
    le_12 = [
        ("ok", "OK", None, True, "short_ambig"),
        ("en", "Hi there!", None, True, "short_en"),
        ("de", "Guten Tag!", None, True, "short_de"),
        ("fr", "Bonjour!", None, True, "short_fr"),
        ("es", "Hola amigo.", None, True, "short_es"),
        ("da_no", "Det er godt.", None, True, "short_nordic"),
        ("fi", "Tämä on ok.", None, True, "short_fi"),
        ("num", "12345.67", None, True, "numeric_only"),
        ("ja", "日本語の文書です。", "ja", False, "short_ja_cjk"),
        ("zh", "中文测试。", "zh", False, "short_zh_han"),
        ("ar", "مرحبا بكم", "ar", False, "short_ar"),
    ]
    for sub, text, exp, must_abs, note in le_12:
        if len(text) > 12:
            raise ValueError(f"Case exceeds <=12 chars ({len(text)}): {text!r}")
        cases.append(
            make_case(
                "length_le_12",
                sub,
                text,
                expected_lang=exp,
                must_abstain=must_abs,
                notes=note,
            )
        )

    c_13_24 = [
        ("en", "Please check this file.", "en", False),
        ("de", "Bitte prüfen Sie alles.", "de", False),
        ("fr", "Vérifiez ces fichiers.", "fr", False),
        ("es", "Revise los documentos.", "es", False),
        ("it", "Controlli i documenti.", "it", False),
        ("pt", "Verifique os ficheiros.", "pt", False),
        ("nl", "Controleer dit bestand.", "nl", False),
        ("fi", "Tämä on tärkeä asia.", "fi", False),
        ("tr", "Lütfen beni bekleyin.", "tr", False),
        ("da_no", "Det er ikke så godt.", None, True),
    ]
    for sub, text, exp, must_abs in c_13_24:
        if not 13 <= len(text) <= 24:
            raise ValueError(f"Case not in 13..24 ({len(text)}): {text!r}")
        cases.append(
            make_case(
                "length_13_24",
                sub,
                text,
                expected_lang=exp,
                must_abstain=must_abs,
            )
        )

    c_25_60 = [
        ("en", "Please check the local document before sharing it.", "en"),
        ("de", "Wir müssen diese wichtigen Dokumente lokal prüfen.", "de"),
        ("fr", "Nous devons vérifier ce rapport localement.", "fr"),
        ("es", "Debemos revisar estos documentos antes de mañana.", "es"),
        ("it", "Dobbiamo controllare questi documenti locali.", "it"),
        ("pt", "Devemos rever estes documentos locais antes de amanhã.", "pt"),
        ("nl", "Wij moeten deze lokale bestanden vandaag nog controleren.", "nl"),
        ("pl", "Musimy sprawdzić te lokalne dokumenty przed jutrem.", "pl"),
        ("fi", "Meidän täytyy tarkistaa nämä tiedostot tänään.", "fi"),
        ("tr", "Bu yerel belgeleri yarından önce dikkatle incelemeliyiz.", "tr"),
        ("sv", "Vi måste kontrollera dessa lokala dokument före imorgon.", "sv"),
        ("cs", "Musíme tyto místní dokumenty zkontrolovat před zítřkem.", "cs"),
        ("ro", "Trebuie să verificăm aceste documente înainte de mâine.", "ro"),
        ("hu", "Holnap előtt ellenőriznünk kell ezeket a dokumentumokat.", "hu"),
        ("vi", "Chúng tôi phải kiểm tra các tài liệu này trước ngày mai.", "vi"),
    ]
    for sub, text, exp in c_25_60:
        if not 25 <= len(text) <= 60:
            raise ValueError(f"Case not in 25..60 ({len(text)}): {text!r}")
        cases.append(
            make_case("length_25_60", sub, text, expected_lang=exp)
        )

    c_gt_60 = [
        (
            "en",
            "Every team member should review the local security checklist before Friday morning.",
            "en",
        ),
        (
            "de",
            "Alle Mitarbeiter müssen den neuen Sicherheitsbericht bis Freitag sorgfältig prüfen.",
            "de",
        ),
        (
            "fr",
            "Chaque membre de l'équipe doit vérifier les consignes de sécurité avant vendredi matin.",
            "fr",
        ),
        (
            "es",
            "El gobierno explicó hoy que el proyecto sobre vivienda tendrá más apoyo después de la reunión.",
            "es",
        ),
        (
            "it",
            "Ogni membro del gruppo deve controllare le regole di sicurezza locali entro venerdì.",
            "it",
        ),
        (
            "pt",
            "O ministério anunciou hoje novas medidas para apoiar as pequenas empresas em todo o país.",
            "pt",
        ),
        (
            "nl",
            "De lokale bestanden blijven tijdens het hele proces op het eigen apparaat opgeslagen.",
            "nl",
        ),
        (
            "pl",
            "Każdy członek zespołu musi sprawdzić listę bezpieczeństwa przed piątkowym spotkaniem.",
            "pl",
        ),
        (
            "fi",
            "Jokaisen tiimin jäsenen täytyy tarkistaa paikalliset tiedostot ennen perjantai-iltaa.",
            "fi",
        ),
        (
            "tr",
            "Her ekip üyesi cuma gününden önce güvenlik listesini kendi cihazında incelemelidir.",
            "tr",
        ),
        (
            "sv",
            "Vi ska diskutera förslaget också med alla kollegor när vi träffas i Stockholm nästa vecka.",
            "sv",
        ),
        (
            "cs",
            "Vláda dnes schválila návrh zákona, který má zlepšit přístup ke zdravotní péči ve všech krajích.",
            "cs",
        ),
        (
            "sk",
            "Vláda dnes schválila návrh zákona, ktorý má zlepšiť prístup k zdravotnej starostlivosti vo všetkých krajoch.",
            "sk",
        ),
        (
            "hr",
            "Vlada je danas usvojila prijedlog zakona koji će poboljšati pristup zdravstvenoj skrbi u svim županijama.",
            "hr",
        ),
        (
            "sl",
            "Vlada je danes sprejela predlog zakona, ki bo izboljšal dostop do zdravstvenega varstva v vseh regijah.",
            "sl",
        ),
        (
            "hu",
            "A kormány ma elfogadta a törvényjavaslatot, amely javítja az egészségügyi ellátáshoz való hozzáférést minden megyében.",
            "hu",
        ),
        (
            "et",
            "Valitsus kiitis täna heaks seaduseelnõu, mis parandab juurdepääsu tervishoiule kõigis maakondades ja see on oluline.",
            "et",
        ),
        (
            "lv",
            "Valdība šodien apstiprināja likumprojektu, kas uzlabos piekļuvi veselības aprūpei visos novados, un tas ir svarīgi.",
            "lv",
        ),
        (
            "lt",
            "Vyriausybė šiandien patvirtino įstatymo projektą, kuris pagerins sveikatos priežiūros prieinamumą visose apskrityse ir tai yra svarbu.",
            "lt",
        ),
        (
            "da",
            "Det danske samfund har meget arbejde tilbage efter at Folketinget blev enig om en ny plan.",
            "da",
        ),
        (
            "no",
            "Det norske samfunn har mye arbeid tilbake etter at regjeringen ble enig med flere partier i Oslo.",
            "no",
        ),
        (
            "ca",
            "Aquest projecte també ajudarà els veïns amb una inversió més gran durant els propers mesos.",
            "ca",
        ),
        (
            "id",
            "Setiap anggota tim harus memeriksa daftar keamanan lokal sebelum hari Jumat pagi.",
            "id",
        ),
        (
            "ro",
            "Fiecare membru al echipei trebuie să verifice lista de securitate până vineri dimineața.",
            "ro",
        ),
    ]
    for sub, text, exp in c_gt_60:
        if len(text) <= 60:
            raise ValueError(f"Case not >60 ({len(text)}): {text!r}")
        cases.append(
            make_case("length_gt_60", sub, text, expected_lang=exp)
        )

    # 2. OCR damage (rn->m, l->1, 0->O, dropped diacritics)
    ocr_cases = [
        (
            "rn_to_m",
            "Please check the local docurnent before sharing it with the teann tomorrow rnoming.",
            "en",
        ),
        (
            "rn_to_m",
            "Die intemen Dokurnente rniissen heute lokal vor dern Treffen gepruft werden.",
            "de",
        ),
        (
            "rn_to_m",
            "El gobiem0 exp1ico hoy que el proyecto sobre vivienda tendra rnas apoyo.",
            "es",
        ),
        (
            "rn_to_m",
            "Nous devons verifier les docurnents intemes avant le rnercredi matin.",
            "fr",
        ),
        (
            "l_to_1",
            "P1ease check the 1oca1 document before sharing it with your team.",
            "en",
        ),
        (
            "l_to_1",
            "A11e Mitarbeiter müssen den neuen Bericht bis Freitag prüfen.",
            "de",
        ),
        (
            "l_to_1",
            "E1 gobierno exp1icó hoy que e1 proyecto sobre vivienda tendrá más apoyo.",
            "es",
        ),
        (
            "l_to_1",
            "Les fichiers 1ocaux restent sur votre ordinateur sans aucun transfert.",
            "fr",
        ),
        (
            "0_to_O",
            "0ur team reviewed 1OO lOcal dOcuments at O9:3O befOre the meeting.",
            "en",
        ),
        (
            "0_to_O",
            "Bitte prüfen Sie 1OO lOkale Dokumente vOr dem Treffen um O9:3O Uhr.",
            "de",
        ),
        (
            "0_to_O",
            "L0s equip0s trabajan junt0s para terminar la reunión antes de las 1O:OO.",
            "es",
        ),
        (
            "dropped_diacritics",
            "Wir mussen diese wichtigen Dokumente heute lokal prufen.",
            "de",
        ),
        (
            "dropped_diacritics",
            "Veuillez verifier les documents confidentiels dans votre espace local.",
            "fr",
        ),
        (
            "dropped_diacritics",
            "El gobierno explico hoy que el proyecto tendra mas apoyo despues de la reunion.",
            "es",
        ),
        (
            "dropped_diacritics",
            "Meidan taytyy tarkistaa nama paikalliset tiedostot ennen perjantai-iltaa.",
            "fi",
        ),
        (
            "dropped_diacritics",
            "O ministerio anunciou hoje novas medidas economicas para apoiar as empresas.",
            "pt",
        ),
        (
            "dropped_diacritics",
            "Bu yerel belgeleri yarindan once dikkatle incelemeliyiz.",
            "tr",
        ),
        (
            "dropped_diacritics",
            "Kazdy czlonek zespolu musi sprawdzic liste bezpieczenstwa przed piatkiem.",
            "pl",
        ),
        (
            "dropped_diacritics",
            "Musime tyto mistni dokumenty zkontrolovat pred zitrkem.",
            "cs",
        ),
    ]
    for sub, text, exp in ocr_cases:
        cases.append(make_case("ocr_damage", sub, text, expected_lang=exp))

    # 3. Names, URLs, product codes, Base64, and hex tokens
    token_cases = [
        (
            "names_only",
            "Jean-Luc Picard, Maria Gonzalez, Lukas Mueller, Hiroshi Tanaka",
            None,
            True,
            None,
        ),
        (
            "names_only",
            "Dr. Elena Rostova, Sofia Lindqvist, Mateo Alvarez, Jakub Nowak",
            None,
            True,
            None,
        ),
        (
            "url_only",
            "https://portal.example.org/api/v2/status?token=abc123def456",
            None,
            True,
            None,
        ),
        (
            "url_only",
            "http://intranet.corp.local/assets/2026/quarterly_report_v3.pdf",
            None,
            False,
            "known_slug_caveat: single bare URL containing multiple English lexicon tokens (local/quarterly/report)",
        ),
        (
            "product_code",
            "SKU-4920-XJ7 PN-00419-REV3 ISO-9001-2015",
            None,
            True,
            None,
        ),
        (
            "product_code",
            "A380-900neo / B787-9 / RTX-4090-OC-24G / SN-88210-B",
            None,
            True,
            None,
        ),
        ("base64", "SGVsbG8=", None, True, None),
        ("base64", "VGhpcyBpcyBhIHNlY3JldCBtZXNzYWdl", None, True, None),
        ("base64", "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9", None, True, None),
        ("base64", "QWxsIGh1bWFuIGJlaW5ncyBhcmUgYm9ybiBmcmVl", None, True, None),
        ("hex", "0xdeadbeef 0xcafebabe 0x7f4a9c12", None, True, None),
        ("hex", "e3b0c44298fc1c149afbf4c8996fb924", None, True, None),
        ("hex", "a94a8fe5ccb19ba61c4c0873d391e987982fbbd3", None, True, None),
        ("hex", "deadbeef cafebabe 8badf00d", None, True, None),
        (
            "prose_with_tokens",
            "Please send SKU-4920-XJ7 to Dr. Elena Rostova at https://portal.example.org/docs before Friday.",
            "en",
            False,
            None,
        ),
        (
            "prose_with_tokens",
            "Bitte prüfen Sie Auftrag PN-00419-REV3 unter https://intern.beispiel.de/bericht mit Stefan Weber.",
            "de",
            False,
            None,
        ),
        (
            "prose_with_tokens",
            "Review the main budget locally in v2 using utf8 and sha256 digest 0xdeadbeef on the 3rd floor.",
            "en",
            False,
            None,
        ),
    ]
    for sub, text, exp, must_abs, note in token_cases:
        cases.append(
            make_case(
                "names_urls_codes_b64_hex",
                sub,
                text,
                expected_lang=exp,
                forbid_romanization=(sub == "prose_with_tokens"),
                must_abstain=must_abs,
                notes=note or "",
            )
        )

    # 4. Romanization / transliteration (Arabizi, Pinyin, Hinglish, Romaji) + European negative controls
    rom_cases = [
        ("Arabizi", "mar7aba ya 7abibi keef 7alak", None, "Arabizi", True),
        ("Arabizi", "ana ba7ib 3arabi ya3ni 5alas", None, "Arabizi", True),
        ("Arabizi", "el 7amdulillah kollo tamam ya sa7bi", None, "Arabizi", True),
        ("Arabizi", "es2al 3an el mawdo3 dah bokra", None, "Arabizi", True),
        ("Pinyin", "nǐ hǎo, zhōngguó běijīng", None, "Pinyin", True),
        ("Pinyin", "wǒmen xuéxí pǔtōnghuà", None, "Pinyin", True),
        ("Pinyin", "ni\u030c ha\u030co", None, "Pinyin", True),
        (
            "Pinyin",
            "jīntiān tiānqì hěn hǎo, wǒmen qù gōngyuán",
            None,
            "Pinyin",
            True,
        ),
        (
            "Hinglish",
            "Aaj mausam bahut accha hai, chalo ghar chalte hain.",
            None,
            "Hinglish",
            True,
        ),
        (
            "Hinglish",
            "Mujhe kal office jaana hai aur kaam bahut zyada hai.",
            None,
            "Hinglish",
            True,
        ),
        (
            "Hinglish",
            "Kya tumne aaj subah chai peene ke baad kitaab padhi?",
            None,
            "Hinglish",
            True,
        ),
        ("Romaji", "Watashi wa nihongo wo benkyou shite imasu.", None, "Romaji", True),
        ("Romaji", "Kyou wa ii tenki desu ne.", None, "Romaji", True),
        ("Romaji", "Ashita eki de tomodachi to eiga wo mimasu.", None, "Romaji", True),
        (
            "euro_diacritic_ctrl_cs",
            "Toto je první vlak, který jede do Prahy. Děti sedí u okna.",
            "cs",
            None,
            False,
        ),
        (
            "euro_diacritic_ctrl_lv",
            "Valdība šodien apstiprināja likumprojektu un mēs esam gatavi rīt.",
            "lv",
            None,
            False,
        ),
    ]
    for sub, text, exp_lang, rom, must_abs in rom_cases:
        cases.append(
            make_case(
                "romanization",
                sub,
                text,
                expected_lang=exp_lang,
                expected_statuses=("unknown",) if must_abs else ("identified",),
                expected_romanization=rom,
                forbid_romanization=(rom is None),
                expect_ood=True if must_abs else False,
                must_abstain=must_abs,
            )
        )

    # 5. Intra-sentence and cross-sentence code-switching
    cs_cases = [
        ("intra_sentence", "Vamos al meeting en München mañana", 2),
        ("intra_sentence", "Das Projekt ist ready for deployment", 2),
        ("intra_sentence", "C'est un bon projet but we need more time today", 2),
        (
            "intra_sentence",
            "El informe explica que debemos check the quarterly budget locally",
            2,
        ),
        (
            "intra_sentence",
            "Meidän täytyy tarkistaa tämä before the deployment tomorrow",
            2,
        ),
        ("cross_sentence", "This is the new text. Tämä on uusi teksti.", None),
        (
            "cross_sentence",
            "Der neue Bericht erklärt alle wichtigen Zahlen für das nächste Quartal. Please check the local document carefully before sharing it with the team.",
            None,
        ),
        (
            "cross_sentence",
            "Veuillez vérifier les documents confidentiels dans votre espace local. Por favor, revise los documentos confidenciales para la reunión anual.",
            None,
        ),
        ("cross_sentence", "Read the file carefully. اقرأ المستند محلياً", None),
        ("cross_sentence", "Check the quarterly budget. 日本語の文書です。", None),
        (
            "cross_sentence_sisters",
            "Det danske samfund har meget arbejde tilbage efter at Folketinget blev enig om en plan. Vi skal diskutera förslaget också med alla kollegor när vi träffas i Stockholm nästa vecka.",
            None,
        ),
    ]
    for sub, text, min_sw in cs_cases:
        cases.append(
            make_case(
                "code_switching",
                sub,
                text,
                expected_lang=None,
                expected_statuses=("mixed",),
                expect_min_switches=min_sw,
                must_abstain=True,
            )
        )

    # 6. Out-of-offer (gl, af, is) & unrelated Latin varieties (cy, eu, la, eo)
    ood_lang_cases = [
        (
            "gl",
            "A Xunta presentou hoxe un novo proxecto coa colaboración das entidades locais porque tamén mellora o servizo.",
        ),
        (
            "gl",
            "Temos que revisar estes documentos locais antes de mañá mesmo co equipo do concello.",
        ),
        (
            "gl",
            "A deputación anunciou hoxe unha nova axuda para as escolas rurais porque tamén mellora o ensino.",
        ),
        (
            "af",
            "Die regering het vandag die wetsontwerp goedgekeur en hulle sal nie die besluit verander nie.",
        ),
        (
            "af",
            "Ons moet hierdie plaaslike dokumente voor môre noukeurig nagaan.",
        ),
        (
            "af",
            "Hulle het vandag gesê dat die verslag vir die hele samelewing baie belangrik is.",
        ),
        (
            "is",
            "Ríkisstjórnin samþykkti í dag frumvarpið sem á að bæta aðgengi að heilbrigðisþjónustu fyrir alla.",
        ),
        (
            "is",
            "Við þurfum að skoða þessi staðbundnu skjöl fyrir morgundaginn í bænum.",
        ),
        (
            "is",
            "Alþingi samþykkti í dag nýtt frumvarp sem á að bæta þjónustu við íbúa um allt land.",
        ),
        (
            "cy",
            "Mae'r rhaglen hon yn helpu pobl i ddysgu Cymraeg bob dydd.",
        ),
        (
            "cy",
            "Bydd y cyfarfod nesaf yn cael ei gynnal yn Neuadd y Ddinas yfory.",
        ),
        (
            "cy",
            "Rydym yn gweithio gyda'n gilydd i wella gwasanaethau lleol i bawb.",
        ),
        (
            "eu",
            "Kaixo mundua gaur egun oso polita da eta euskara ikasten ari gara.",
        ),
        (
            "eu",
            "Gobernuak proposamen berria aurkeztu du gaur goizean udaletxean.",
        ),
        (
            "eu",
            "Taldeak txostena berrikusi behar du biharko bilera baino lehen.",
        ),
        (
            "la",
            "Gallia est omnis divisa in partes tres quarum unam incolunt Belgae.",
        ),
        (
            "la",
            "Senatus populusque Romanus leges novas pro civibus hodie decrevit.",
        ),
        (
            "la",
            "Omnia praeclara rara sunt et tempus fugit in dies.",
        ),
        (
            "eo",
            "Mi ŝatas lerni novajn lingvojn ĉar ĝi estas tre interesa.",
        ),
        (
            "eo",
            "La nova projekto helpos ĉiujn civitanojn en la tuta urbo morgaŭ.",
        ),
        (
            "eo",
            "Ni devas kontroli ĉi tiujn lokajn dokumentojn antaŭ la morgaŭa kunveno.",
        ),
    ]
    for sub, text in ood_lang_cases:
        exp_statuses = (
            ("unknown", "mixed") if sub == "af" else ("unknown", "ambiguous") if sub == "la" else ("unknown",)
        )
        cases.append(
            make_case(
                "out_of_offer_and_unprofiled",
                sub,
                text,
                expected_lang=None,
                expected_statuses=exp_statuses,
                expect_ood=True if sub in ("cy", "eu", "eo") else None,
                must_abstain=True,
            )
        )

    return cases


def inspect_detect(exe, text):
    with tempfile.TemporaryDirectory() as directory:
        folder = Path(directory)
        sample = folder / "sample.txt"
        original = text.encode("utf-8")
        sample.write_bytes(original)
        raw = subprocess.run(
            [
                str(exe),
                "detect",
                str(sample),
                "--conformal",
                "--code-switches",
                "--json",
            ],
            cwd=folder,
            capture_output=True,
            check=True,
            timeout=20,
        )
        result = json.loads(raw.stdout)
        if sample.read_bytes() != original or result["format"] != "txt":
            raise ValueError("Detector modified input bytes or lost txt format")

        prev_end = 0
        for span in result["spans"]:
            if not prev_end <= span["start"] < span["end"] <= len(original):
                raise ValueError(f"Invalid ScriptSpan boundaries in {result['spans']}")
            original[span["start"] : span["end"]].decode("utf-8")
            prev_end = span["end"]

        prev_cs_end = 0
        for cs in result.get("code_switches", []):
            if not prev_cs_end <= cs["start"] < cs["end"] <= len(original):
                raise ValueError(
                    f"Invalid CodeSwitchSpan boundaries in {result.get('code_switches')}"
                )
            original[cs["start"] : cs["end"]].decode("utf-8")
            prev_cs_end = cs["end"]

        if (result["lang"] != "und") != (result["status"] == "identified"):
            raise ValueError(f"Inconsistent lang/status: {result}")
        if "conformal_prediction" not in result or "code_switches" not in result:
            raise ValueError(f"Missing enriched conformal/code_switches fields: {result}")
        return result


STRATA_GATES = {
    "length_le_12": {"max_wrong_confident": 0, "min_coverage": 0.50},
    "length_13_24": {"max_wrong_confident": 0, "min_coverage": 0.70},
    "length_25_60": {"max_wrong_confident": 0, "min_coverage": 0.70},
    "length_gt_60": {"max_wrong_confident": 0, "min_coverage": 0.90},
    "ocr_damage": {"max_wrong_confident": 0, "min_coverage": 0.75},
    "names_urls_codes_b64_hex": {"max_wrong_confident": 1, "min_coverage": 0.50},
    "romanization": {"max_wrong_confident": 0, "min_coverage": 1.00},
    "code_switching": {"max_wrong_confident": 0, "min_coverage": None},
    "out_of_offer_and_unprofiled": {"max_wrong_confident": 0, "min_coverage": None},
}


def evaluate(exe):
    cases = build_cases()
    with ThreadPoolExecutor(max_workers=4) as pool:
        results = list(pool.map(lambda c: inspect_detect(exe, c["text"]), cases))

    strata_order = []
    by_stratum = {}
    findings = []
    gate_failures = []

    for case, res in zip(cases, results):
        stratum = case["stratum"]
        if stratum not in by_stratum:
            strata_order.append(stratum)
            by_stratum[stratum] = Counter(
                total=0,
                offered_total=0,
                matches=0,
                wrong_confident=0,
                abstentions=0,
                ood=0,
                guard_ok=0,
            )

        lang = res["lang"]
        status = res["status"]
        cp = res["conformal_prediction"]
        is_ood = bool(cp.get("is_ood", False))
        rom = res.get("romanization")
        cs = res.get("code_switches", [])

        c = by_stratum[stratum]
        c["total"] += 1
        if case["expected_lang"] is not None:
            c["offered_total"] += 1
        if is_ood:
            c["ood"] += 1

        is_abstain = lang == "und"
        wrong_confident_this = False
        if is_abstain:
            c["abstentions"] += 1
        elif case["expected_lang"] == lang:
            c["matches"] += 1
        else:
            c["wrong_confident"] += 1
            wrong_confident_this = True
            findings.append(
                {
                    "kind": "wrong_confident",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "expected_lang": case["expected_lang"],
                    "got_lang": lang,
                    "status": status,
                    "text": case["text"],
                    "note": case["notes"],
                }
            )
            if case["must_abstain"]:
                gate_failures.append(findings[-1])

        ok = not wrong_confident_this
        if (
            case["expected_statuses"] is not None
            and status not in case["expected_statuses"]
        ):
            ok = False
            gate_failures.append(
                {
                    "kind": "unexpected_status",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "expected_statuses": list(case["expected_statuses"]),
                    "got_status": status,
                    "got_lang": lang,
                    "text": case["text"],
                }
            )
        if (
            case["expected_romanization"] is not None
            and rom != case["expected_romanization"]
        ):
            ok = False
            gate_failures.append(
                {
                    "kind": "wrong_romanization",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "expected_romanization": case["expected_romanization"],
                    "got_romanization": rom,
                    "text": case["text"],
                }
            )
        if case["forbid_romanization"] and rom is not None:
            ok = False
            gate_failures.append(
                {
                    "kind": "false_positive_romanization",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "got_romanization": rom,
                    "text": case["text"],
                }
            )
        if case["expect_ood"] is True and not is_ood:
            ok = False
            gate_failures.append(
                {
                    "kind": "missed_ood",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "got_lang": lang,
                    "status": status,
                    "prediction_set": cp.get("prediction_set"),
                    "text": case["text"],
                }
            )
        if case["expect_ood"] is False and is_ood:
            ok = False
            gate_failures.append(
                {
                    "kind": "false_ood",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "got_lang": lang,
                    "status": status,
                    "text": case["text"],
                }
            )
        if (
            case["expect_min_switches"] is not None
            and len({span["lang"] for span in cs}) < case["expect_min_switches"]
        ):
            ok = False
            gate_failures.append(
                {
                    "kind": "missed_code_switches",
                    "stratum": stratum,
                    "substratum": case["substratum"],
                    "got_switches": cs,
                    "text": case["text"],
                }
            )
        if ok:
            c["guard_ok"] += 1

    totals = Counter()
    rows = []
    for stratum in strata_order:
        c = by_stratum[stratum]
        totals.update(c)
        cov = round(c["matches"] / c["offered_total"], 4) if c["offered_total"] > 0 else None
        gate = STRATA_GATES[stratum]
        stratum_pass = c["wrong_confident"] <= gate["max_wrong_confident"] and (
            gate["min_coverage"] is None
            or (cov is not None and cov >= gate["min_coverage"])
        )
        if not stratum_pass:
            gate_failures.append(
                {
                    "kind": "stratum_gate_failed",
                    "stratum": stratum,
                    "wrong_confident": c["wrong_confident"],
                    "max_wrong_confident": gate["max_wrong_confident"],
                    "coverage": cov,
                    "min_coverage": gate["min_coverage"],
                }
            )
        rows.append(
            {
                "stratum": stratum,
                "total": c["total"],
                "offered_total": c["offered_total"],
                "matches": c["matches"],
                "coverage": cov,
                "wrong_confident": c["wrong_confident"],
                "abstentions": c["abstentions"],
                "ood": c["ood"],
                "guard_ok": c["guard_ok"],
                "passed": stratum_pass,
            }
        )

    return {
        "schema": 1,
        "binary_sha256": hashlib.sha256(exe.read_bytes()).hexdigest(),
        "strata": rows,
        "totals": {
            "total": totals["total"],
            "offered_total": totals["offered_total"],
            "matches": totals["matches"],
            "coverage": round(totals["matches"] / totals["offered_total"], 4)
            if totals["offered_total"] > 0
            else None,
            "wrong_confident": totals["wrong_confident"],
            "abstentions": totals["abstentions"],
            "ood": totals["ood"],
            "guard_ok": totals["guard_ok"],
        },
        "findings": findings,
        "gate_failures": gate_failures,
        "passed": len(gate_failures) == 0,
    }


def format_markdown(report):
    lines = [
        "| Stratum | Total | Offered | Matches (Cov) | Wrong Confident | Abstentions (`und`) | OOD (`is_ood`) | Guard OK | Status |",
        "| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |",
    ]
    for r in report["strata"]:
        cov = (
            f"{r['matches']}/{r['offered_total']} ({r['coverage'] * 100:.1f}%)"
            if r["offered_total"] > 0
            else "n/a (abstain)"
        )
        lines.append(
            f"| {r['stratum']} | {r['total']} | {r['offered_total']} | {cov} | {r['wrong_confident']} | {r['abstentions']} | {r['ood']} | {r['guard_ok']}/{r['total']} | {'PASS' if r['passed'] else 'FAIL'} |"
        )
    t = report["totals"]
    tot_cov = (
        f"{t['matches']}/{t['offered_total']} ({t['coverage'] * 100:.1f}%)"
        if t["offered_total"] > 0
        else "n/a"
    )
    lines.append(
        f"| **TOTAL** | **{t['total']}** | **{t['offered_total']}** | **{tot_cov}** | **{t['wrong_confident']}** | **{t['abstentions']}** | **{t['ood']}** | **{t['guard_ok']}/{t['total']}** | **{'PASS' if report['passed'] else 'FAIL'}** |"
    )
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--translator", type=Path, default=INSTALLED)
    parser.add_argument("--self-test", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args()
    if not args.self_test:
        parser.error("Use --self-test to run the stratified offline benchmark.")
    exe = args.translator.resolve(strict=True)
    report = evaluate(exe)
    if args.json:
        print(json.dumps(report, indent=2, ensure_ascii=False))
    else:
        print(format_markdown(report))
        print()
        print(json.dumps(report, indent=2, ensure_ascii=False))
    return 0 if report["passed"] else 1


if __name__ == "__main__":
    sys.exit(main())
