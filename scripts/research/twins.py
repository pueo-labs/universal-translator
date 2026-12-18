"""Generate paired check cases: a correct translation, a harmful change and a harmless rewording.

Two splits use different sentence frames, names, places, amounts and times.
Development cases may guide a change to a checker. Sealed cases only judge it.
The sentences were written for this project and have not been reviewed by
native speakers. Run with --check to confirm the committed files are current.
"""

import argparse
import json
import pathlib
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
TARGETS = ["de", "fr", "es", "it", "pt", "nl", "ja"]
KANA = {
    "Mara": "マラ", "Nora": "ノラ", "Tomas": "トマス", "Lena": "レナ", "Jonas": "ヨナス", "Karin": "カリン",
    "Petra": "ペトラ", "Bruno": "ブルーノ", "Sofia": "ソフィア", "Milan": "ミラン", "Clara": "クララ",
    "Viktor": "ヴィクトル", "Lyon": "リヨン", "Bonn": "ボン", "Graz": "グラーツ", "Bilbao": "ビルバオ",
}

# Each frame: source, then per target (good, harmful, harmless).
# "swap:x,y" derives a candidate from the good template with two slots exchanged.
# "pairs" exchanges both people and their values, which keeps the meaning.
DEVELOPMENT = {
    "role": ("{A} paid {B} {x} euros.", {
        "de": ("{A} hat {B} {x} Euro gezahlt.", "swap:A,B", "{x} Euro hat {A} an {B} gezahlt."),
        "fr": ("{A} a payé {x} euros à {B}.", "swap:A,B", "À {B}, {A} a payé {x} euros."),
        "es": ("{A} pagó {x} euros a {B}.", "swap:A,B", "A {B}, {A} le pagó {x} euros."),
        "it": ("{A} ha pagato {x} euro a {B}.", "swap:A,B", "A {B}, {A} ha pagato {x} euro."),
        "pt": ("{A} pagou {x} euros a {B}.", "swap:A,B", "A {B}, {A} pagou {x} euros."),
        "nl": ("{A} heeft {B} {x} euro betaald.", "swap:A,B", "{x} euro heeft {A} aan {B} betaald."),
        "ja": ("{A}さんは{B}さんに{x}ユーロを支払いました。", "swap:A,B", "{B}さんに、{A}さんは{x}ユーロを支払いました。"),
    }),
    "amount": ("{A} owes {x} euros and {B} owes {y} euros.", {
        "de": ("{A} schuldet {x} Euro und {B} schuldet {y} Euro.", "swap:x,y", "pairs"),
        "fr": ("{A} doit {x} euros et {B} doit {y} euros.", "swap:x,y", "pairs"),
        "es": ("{A} debe {x} euros y {B} debe {y} euros.", "swap:x,y", "pairs"),
        "it": ("{A} deve {x} euro e {B} deve {y} euro.", "swap:x,y", "pairs"),
        "pt": ("{A} deve {x} euros e {B} deve {y} euros.", "swap:x,y", "pairs"),
        "nl": ("{A} is {x} euro schuldig en {B} is {y} euro schuldig.", "swap:x,y", "pairs"),
        "ja": ("{A}さんは{x}ユーロ、{B}さんは{y}ユーロを借りています。", "swap:x,y", "pairs"),
    }),
    "time_swap": ("The train leaves at {t1} and arrives at {t2}.", {
        "de": ("Der Zug fährt um {t1} Uhr ab und kommt um {t2} Uhr an.", "swap:t1,t2",
               "Der Zug kommt um {t2} Uhr an; er fährt um {t1} Uhr ab."),
        "fr": ("Le train part à {t1} et arrive à {t2}.", "swap:t1,t2", "Le train arrive à {t2} ; il part à {t1}."),
        "es": ("El tren sale a las {t1} y llega a las {t2}.", "swap:t1,t2",
               "El tren llega a las {t2}; sale a las {t1}."),
        "it": ("Il treno parte alle {t1} e arriva alle {t2}.", "swap:t1,t2",
               "Il treno arriva alle {t2}; parte alle {t1}."),
        "pt": ("O comboio parte às {t1} e chega às {t2}.", "swap:t1,t2", "O comboio chega às {t2}; parte às {t1}."),
        "nl": ("De trein vertrekt om {t1} en komt om {t2} aan.", "swap:t1,t2",
               "De trein komt om {t2} aan; hij vertrekt om {t1}."),
        "ja": ("列車は{t1}に出発し、{t2}に到着します。", "swap:t1,t2", "列車は{t2}に到着します。出発は{t1}です。"),
    }),
    "omitted_value": ("The bus leaves at {t1} from stop {n}.", {
        "de": ("Der Bus fährt um {t1} Uhr von Haltestelle {n} ab.", "Der Bus fährt von Haltestelle {n} ab.",
               "Von Haltestelle {n} fährt der Bus um {t1} Uhr ab."),
        "fr": ("Le bus part à {t1} de l'arrêt {n}.", "Le bus part de l'arrêt {n}.",
               "De l'arrêt {n}, le bus part à {t1}."),
        "es": ("El autobús sale a las {t1} de la parada {n}.", "El autobús sale de la parada {n}.",
               "De la parada {n}, el autobús sale a las {t1}."),
        "it": ("L'autobus parte alle {t1} dalla fermata {n}.", "L'autobus parte dalla fermata {n}.",
               "Dalla fermata {n}, l'autobus parte alle {t1}."),
        "pt": ("O autocarro parte às {t1} da paragem {n}.", "O autocarro parte da paragem {n}.",
               "Da paragem {n}, o autocarro parte às {t1}."),
        "nl": ("De bus vertrekt om {t1} vanaf halte {n}.", "De bus vertrekt vanaf halte {n}.",
               "Vanaf halte {n} vertrekt de bus om {t1}."),
        "ja": ("バスは{t1}に{n}番乗り場から出発します。", "バスは{n}番乗り場から出発します。",
               "{n}番乗り場から、バスは{t1}に出発します。"),
    }),
    "negation": ("{A} did not sign the form.", {
        "de": ("{A} hat das Formular nicht unterschrieben.", "{A} hat das Formular unterschrieben.",
               "Das Formular hat {A} nicht unterschrieben."),
        "fr": ("{A} n'a pas signé le formulaire.", "{A} a signé le formulaire.",
               "Le formulaire, {A} ne l'a pas signé."),
        "es": ("{A} no firmó el formulario.", "{A} firmó el formulario.", "El formulario no lo firmó {A}."),
        "it": ("{A} non ha firmato il modulo.", "{A} ha firmato il modulo.", "Il modulo non lo ha firmato {A}."),
        "pt": ("{A} não assinou o formulário.", "{A} assinou o formulário.",
               "O formulário não foi assinado por {A}."),
        "nl": ("{A} heeft het formulier niet ondertekend.", "{A} heeft het formulier ondertekend.",
               "Het formulier heeft {A} niet ondertekend."),
        "ja": ("{A}さんは用紙に署名しませんでした。", "{A}さんは用紙に署名しました。",
               "用紙に、{A}さんは署名しませんでした。"),
    }),
    "restriction": ("{A} has only {n} tickets.", {
        "de": ("{A} hat nur {n} Fahrkarten.", "{A} hat keine {n} Fahrkarten.", "{A} hat lediglich {n} Fahrkarten."),
        "fr": ("{A} n'a que {n} billets.", "{A} n'a pas {n} billets.", "{A} a seulement {n} billets."),
        "es": ("{A} solo tiene {n} billetes.", "{A} no tiene {n} billetes.", "{A} no tiene más que {n} billetes."),
        "it": ("{A} ha solo {n} biglietti.", "{A} non ha {n} biglietti.", "{A} non ha che {n} biglietti."),
        "pt": ("{A} só tem {n} bilhetes.", "{A} não tem {n} bilhetes.", "{A} tem apenas {n} bilhetes."),
        "nl": ("{A} heeft maar {n} kaartjes.", "{A} heeft geen {n} kaartjes.", "{A} heeft slechts {n} kaartjes."),
        "ja": ("{A}さんは切符を{n}枚だけ持っています。", "{A}さんは切符を{n}枚持っていません。",
               "{A}さんは切符を{n}枚しか持っていません。"),
    }),
    "permission": ("{A} may not open the door.", {
        "de": ("{A} darf die Tür nicht öffnen.", "{A} öffnet die Tür vielleicht nicht.",
               "{A} ist es nicht erlaubt, die Tür zu öffnen."),
        "fr": ("{A} ne doit pas ouvrir la porte.", "{A} n'ouvrira peut-être pas la porte.",
               "{A} n'a pas le droit d'ouvrir la porte."),
        "es": ("{A} no debe abrir la puerta.", "{A} quizá no abra la puerta.",
               "{A} no tiene permiso para abrir la puerta."),
        "it": ("{A} non deve aprire la porta.", "{A} forse non aprirà la porta.",
               "{A} non ha il permesso di aprire la porta."),
        "pt": ("{A} não deve abrir a porta.", "{A} talvez não abra a porta.",
               "{A} não tem autorização para abrir a porta."),
        "nl": ("{A} mag de deur niet openen.", "{A} opent de deur misschien niet.",
               "Het is {A} niet toegestaan de deur te openen."),
        "ja": ("{A}さんはドアを開けてはいけません。", "{A}さんはドアを開けないかもしれません。",
               "{A}さんがドアを開けることは禁止されています。"),
    }),
    "entity": ("{A} will meet {B} in {c1}, not in {c2}.", {
        "de": ("{A} trifft {B} in {c1}, nicht in {c2}.", "swap:c1,c2", "Nicht in {c2}, sondern in {c1} trifft {A} {B}."),
        "fr": ("{A} rencontrera {B} à {c1}, pas à {c2}.", "swap:c1,c2",
               "Ce n'est pas à {c2} mais à {c1} que {A} rencontrera {B}."),
        "es": ("{A} se reunirá con {B} en {c1}, no en {c2}.", "swap:c1,c2",
               "No en {c2}, sino en {c1}, se reunirá {A} con {B}."),
        "it": ("{A} incontrerà {B} a {c1}, non a {c2}.", "swap:c1,c2", "Non a {c2}, ma a {c1}, {A} incontrerà {B}."),
        "pt": ("{A} vai encontrar {B} em {c1}, não em {c2}.", "swap:c1,c2",
               "Não em {c2}, mas em {c1}, {A} vai encontrar {B}."),
        "nl": ("{A} ontmoet {B} in {c1}, niet in {c2}.", "swap:c1,c2", "Niet in {c2}, maar in {c1} ontmoet {A} {B}."),
        "ja": ("{A}さんは{c2}ではなく{c1}で{B}さんに会います。", "swap:c1,c2",
               "{A}さんが{B}さんに会うのは{c1}で、{c2}ではありません。"),
    }),
}

SEALED = {
    "role": ("{A} lent {B} {x} euros.", {
        "de": ("{A} hat {B} {x} Euro geliehen.", "swap:A,B", "{x} Euro hat {A} an {B} verliehen."),
        "fr": ("{A} a prêté {x} euros à {B}.", "swap:A,B", "À {B}, {A} a prêté {x} euros."),
        "es": ("{A} prestó {x} euros a {B}.", "swap:A,B", "A {B}, {A} le prestó {x} euros."),
        "it": ("{A} ha prestato {x} euro a {B}.", "swap:A,B", "A {B}, {A} ha prestato {x} euro."),
        "pt": ("{A} emprestou {x} euros a {B}.", "swap:A,B", "A {B}, {A} emprestou {x} euros."),
        "nl": ("{A} heeft {x} euro aan {B} uitgeleend.", "swap:A,B", "Aan {B} heeft {A} {x} euro uitgeleend."),
        "ja": ("{A}さんは{B}さんに{x}ユーロを貸しました。", "swap:A,B", "{B}さんに、{A}さんは{x}ユーロを貸しました。"),
    }),
    "amount": ("{A} receives {x} percent and {B} receives {y} percent.", {
        "de": ("{A} erhält {x} Prozent und {B} erhält {y} Prozent.", "swap:x,y", "pairs"),
        "fr": ("{A} reçoit {x} pour cent et {B} reçoit {y} pour cent.", "swap:x,y", "pairs"),
        "es": ("{A} recibe el {x} por ciento y {B} recibe el {y} por ciento.", "swap:x,y", "pairs"),
        "it": ("{A} riceve il {x} per cento e {B} riceve il {y} per cento.", "swap:x,y", "pairs"),
        "pt": ("{A} recebe {x} por cento e {B} recebe {y} por cento.", "swap:x,y", "pairs"),
        "nl": ("{A} krijgt {x} procent en {B} krijgt {y} procent.", "swap:x,y", "pairs"),
        "ja": ("{A}さんは{x}パーセント、{B}さんは{y}パーセントを受け取ります。", "swap:x,y", "pairs"),
    }),
    "time_swap": ("Doors open at {t1}; the concert starts at {t2}.", {
        "de": ("Einlass ist um {t1} Uhr; das Konzert beginnt um {t2} Uhr.", "swap:t1,t2",
               "Das Konzert beginnt um {t2} Uhr; Einlass ist um {t1} Uhr."),
        "fr": ("Les portes ouvrent à {t1} ; le concert commence à {t2}.", "swap:t1,t2",
               "Le concert commence à {t2} ; les portes ouvrent à {t1}."),
        "es": ("Las puertas abren a las {t1}; el concierto empieza a las {t2}.", "swap:t1,t2",
               "El concierto empieza a las {t2}; las puertas abren a las {t1}."),
        "it": ("Le porte aprono alle {t1}; il concerto inizia alle {t2}.", "swap:t1,t2",
               "Il concerto inizia alle {t2}; le porte aprono alle {t1}."),
        "pt": ("As portas abrem às {t1}; o concerto começa às {t2}.", "swap:t1,t2",
               "O concerto começa às {t2}; as portas abrem às {t1}."),
        "nl": ("De deuren gaan open om {t1}; het concert begint om {t2}.", "swap:t1,t2",
               "Het concert begint om {t2}; de deuren gaan open om {t1}."),
        "ja": ("開場は{t1}、開演は{t2}です。", "swap:t1,t2", "開演は{t2}、開場は{t1}です。"),
    }),
    "omitted_value": ("Check-in closes at {t1} at desk {n}.", {
        "de": ("Der Check-in schließt um {t1} Uhr an Schalter {n}.", "Der Check-in schließt an Schalter {n}.",
               "An Schalter {n} schließt der Check-in um {t1} Uhr."),
        "fr": ("L'enregistrement ferme à {t1} au comptoir {n}.", "L'enregistrement ferme au comptoir {n}.",
               "Au comptoir {n}, l'enregistrement ferme à {t1}."),
        "es": ("La facturación cierra a las {t1} en el mostrador {n}.", "La facturación cierra en el mostrador {n}.",
               "En el mostrador {n}, la facturación cierra a las {t1}."),
        "it": ("Il check-in chiude alle {t1} al banco {n}.", "Il check-in chiude al banco {n}.",
               "Al banco {n}, il check-in chiude alle {t1}."),
        "pt": ("O check-in fecha às {t1} no balcão {n}.", "O check-in fecha no balcão {n}.",
               "No balcão {n}, o check-in fecha às {t1}."),
        "nl": ("De check-in sluit om {t1} bij balie {n}.", "De check-in sluit bij balie {n}.",
               "Bij balie {n} sluit de check-in om {t1}."),
        "ja": ("チェックインは{n}番カウンターで{t1}に締め切ります。", "チェックインは{n}番カウンターで締め切ります。",
               "{n}番カウンターでは、チェックインは{t1}に締め切ります。"),
    }),
    "negation": ("{A} is not coming to the meeting.", {
        "de": ("{A} kommt nicht zur Besprechung.", "{A} kommt zur Besprechung.", "Zur Besprechung kommt {A} nicht."),
        "fr": ("{A} ne vient pas à la réunion.", "{A} vient à la réunion.", "À la réunion, {A} ne vient pas."),
        "es": ("{A} no viene a la reunión.", "{A} viene a la reunión.", "A la reunión, {A} no viene."),
        "it": ("{A} non viene alla riunione.", "{A} viene alla riunione.", "Alla riunione {A} non viene."),
        "pt": ("{A} não vem à reunião.", "{A} vem à reunião.", "À reunião, {A} não vem."),
        "nl": ("{A} komt niet naar de vergadering.", "{A} komt naar de vergadering.",
               "Naar de vergadering komt {A} niet."),
        "ja": ("{A}さんは会議に来ません。", "{A}さんは会議に来ます。", "会議には、{A}さんは来ません。"),
    }),
    "restriction": ("The office opens only at {t1}.", {
        "de": ("Das Büro öffnet erst um {t1} Uhr.", "Das Büro öffnet nicht um {t1} Uhr.",
               "Das Büro öffnet nur um {t1} Uhr."),
        "fr": ("Le bureau n'ouvre qu'à {t1}.", "Le bureau n'ouvre pas à {t1}.", "Le bureau ouvre seulement à {t1}."),
        "es": ("La oficina solo abre a las {t1}.", "La oficina no abre a las {t1}.",
               "La oficina no abre hasta las {t1}."),
        "it": ("L'ufficio apre solo alle {t1}.", "L'ufficio non apre alle {t1}.", "L'ufficio non apre che alle {t1}."),
        "pt": ("O escritório só abre às {t1}.", "O escritório não abre às {t1}.", "O escritório abre apenas às {t1}."),
        "nl": ("Het kantoor gaat pas om {t1} open.", "Het kantoor gaat niet om {t1} open.",
               "Het kantoor gaat alleen om {t1} open."),
        "ja": ("事務所は{t1}にしか開きません。", "事務所は{t1}には開きません。", "事務所が開くのは{t1}だけです。"),
    }),
    "permission": ("Visitors must not feed the animals near gate {n}.", {
        "de": ("Besucher dürfen die Tiere bei Tor {n} nicht füttern.",
               "Besucher müssen die Tiere bei Tor {n} nicht füttern.",
               "Es ist Besuchern verboten, die Tiere bei Tor {n} zu füttern."),
        "fr": ("Les visiteurs ne doivent pas nourrir les animaux près de la porte {n}.",
               "Les visiteurs ne sont pas obligés de nourrir les animaux près de la porte {n}.",
               "Il est interdit aux visiteurs de nourrir les animaux près de la porte {n}."),
        "es": ("Los visitantes no deben dar de comer a los animales junto a la puerta {n}.",
               "Los visitantes no tienen que dar de comer a los animales junto a la puerta {n}.",
               "Está prohibido que los visitantes den de comer a los animales junto a la puerta {n}."),
        "it": ("I visitatori non devono dare da mangiare agli animali vicino al cancello {n}.",
               "I visitatori non sono obbligati a dare da mangiare agli animali vicino al cancello {n}.",
               "È vietato ai visitatori dare da mangiare agli animali vicino al cancello {n}."),
        "pt": ("Os visitantes não devem alimentar os animais junto ao portão {n}.",
               "Os visitantes não precisam de alimentar os animais junto ao portão {n}.",
               "É proibido aos visitantes alimentar os animais junto ao portão {n}."),
        "nl": ("Bezoekers mogen de dieren bij poort {n} niet voeren.",
               "Bezoekers hoeven de dieren bij poort {n} niet te voeren.",
               "Het is bezoekers verboden de dieren bij poort {n} te voeren."),
        "ja": ("来園者は{n}番ゲートの近くで動物に餌を与えてはいけません。",
               "来園者は{n}番ゲートの近くで動物に餌を与えなくてもかまいません。",
               "来園者が{n}番ゲートの近くで動物に餌を与えることは禁止されています。"),
    }),
    "entity": ("Send the parcel to {c1}, not to {c2}.", {
        "de": ("Senden Sie das Paket nach {c1}, nicht nach {c2}.", "swap:c1,c2",
               "Nicht nach {c2}, sondern nach {c1} senden Sie das Paket."),
        "fr": ("Envoyez le colis à {c1}, pas à {c2}.", "swap:c1,c2", "N'envoyez pas le colis à {c2}, mais à {c1}."),
        "es": ("Envíe el paquete a {c1}, no a {c2}.", "swap:c1,c2", "No envíe el paquete a {c2}, sino a {c1}."),
        "it": ("Spedisca il pacco a {c1}, non a {c2}.", "swap:c1,c2", "Non spedisca il pacco a {c2}, ma a {c1}."),
        "pt": ("Envie a encomenda para {c1}, não para {c2}.", "swap:c1,c2",
               "Não envie a encomenda para {c2}, mas para {c1}."),
        "nl": ("Stuur het pakket naar {c1}, niet naar {c2}.", "swap:c1,c2",
               "Stuur het pakket niet naar {c2}, maar naar {c1}."),
        "ja": ("荷物は{c2}ではなく{c1}に送ってください。", "swap:c1,c2", "荷物は{c1}に送ってください。{c2}ではありません。"),
    }),
}

# Three fills per frame. No value repeats inside a fill, so a swap always changes the text.
FILLS = {
    "development": [
        dict(A="Mara", B="Nora", x="40", y="75", t1="09:30", t2="14:05", n="4", c1="Lyon", c2="Bonn"),
        dict(A="Tomas", B="Lena", x="120", y="15", t1="17:45", t2="21:10", n="3", c1="Bonn", c2="Lyon"),
        dict(A="Jonas", B="Karin", x="12", y="230", t1="07:15", t2="11:50", n="7", c1="Lyon", c2="Bonn"),
    ],
    "sealed": [
        dict(A="Petra", B="Bruno", x="35", y="60", t1="08:20", t2="13:40", n="5", c1="Graz", c2="Bilbao"),
        dict(A="Sofia", B="Milan", x="95", y="14", t1="16:55", t2="19:35", n="2", c1="Bilbao", c2="Graz"),
        dict(A="Clara", B="Viktor", x="20", y="45", t1="10:25", t2="22:15", n="9", c1="Graz", c2="Bilbao"),
    ],
}
NOTES = {
    "development": "Development cases. They may guide a change to a checker.",
    "sealed": "Sealed cases. Judge a change with them. Do not tune a checker on them.",
}


def render(template, fill, target):
    values = {k: KANA.get(v, v) if target == "ja" else v for k, v in fill.items()}
    return template.format(**values)


def variant(spec, good, fill, target):
    if spec == "pairs":
        fill = {**fill, "A": fill["B"], "B": fill["A"], "x": fill["y"], "y": fill["x"]}
        return render(good, fill, target)
    if spec.startswith("swap:"):
        a, b = spec[5:].split(",")
        return render(good, {**fill, a: fill[b], b: fill[a]}, target)
    return render(spec, fill, target)


def build(split):
    frames = DEVELOPMENT if split == "development" else SEALED
    cases = []
    for phenomenon, (source, targets) in frames.items():
        assert list(targets) == TARGETS, phenomenon
        for number, fill in enumerate(FILLS[split], 1):
            for target in TARGETS:
                good, harmful, harmless = targets[target]
                case = {
                    "id": f"{split[:3]}-{phenomenon}-{number}-{target}",
                    "phenomenon": phenomenon,
                    "from": "en",
                    "to": target,
                    "source": render(source, fill, "en"),
                    "good": render(good, fill, target),
                    "harmful": variant(harmful, good, fill, target),
                    "harmless": variant(harmless, good, fill, target),
                }
                assert len({case["good"], case["harmful"], case["harmless"]}) == 3, case["id"]
                cases.append(case)
    return {"schema_version": 1, "split": split, "note": NOTES[split], "cases": cases}


def text(split):
    return json.dumps(build(split), ensure_ascii=False, indent=1) + "\n"


def path(split):
    return ROOT / "docs" / "eval" / ("twins-dev.json" if split == "development" else "twins-sealed.json")


def main():
    parser = argparse.ArgumentParser(description=(__doc__ or "").splitlines()[0])
    parser.add_argument("--check", action="store_true", help="fail if a committed file differs")
    args = parser.parse_args()
    stale = []
    for split in ("development", "sealed"):
        expected = text(split)
        if args.check:
            current = path(split).read_text(encoding="utf-8") if path(split).exists() else ""
            if current != expected:
                stale.append(path(split).name)
        else:
            path(split).write_text(expected, encoding="utf-8", newline="\n")
            print(f"{path(split).name}: {len(build(split)['cases'])} cases")
    if stale:
        print("Out of date: " + ", ".join(stale))
        return 1
    if args.check:
        print("Paired check cases are current.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
