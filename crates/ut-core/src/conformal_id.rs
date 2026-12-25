//! Conformal open-set language identification, Viterbi HMM sub-sentence
//! code-switch segmentation, and romanization / transliteration detection.
//!
//! All algorithms are pure-Rust, deterministic, and zero-dependency beyond
//! `ut-core`'s existing workspace dependencies.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use unicode_segmentation::UnicodeSegmentation;

/// Default miscoverage level `alpha` (target coverage `1 - alpha = 0.90`).
pub const DEFAULT_CONFORMAL_ALPHA: f64 = 0.10;

const N_LANGS: usize = 28;
const SOFTMAX_TEMP: f64 = 2.25;
const ENERGY_TEMP: f64 = 1.0;
const OOD_ENERGY_THRESHOLD: f64 = -0.85;
const MIN_LATIN_CHARS: usize = 4;

/// Result of split-conformal open-set prediction over Latin-script profiles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConformalPrediction {
    /// Calibrated set of plausible ISO-639-1 language codes (empty when `is_ood`).
    pub prediction_set: Vec<String>,
    /// Requested miscoverage rate `alpha` in `(0, 1)`.
    pub alpha: f64,
    /// Margin between the best and runner-up LAC nonconformity scores (`r_(2) - r_(1)`).
    pub nonconformity_gap: f64,
    /// Helmholtz free energy `-T * log sum_l exp(s_l / T)` (higher means more OOD).
    pub open_set_energy: f64,
    /// True when open-set energy or structural checks reject the input as out-of-distribution.
    pub is_ood: bool,
}

/// A contiguous sub-sentence language span recovered by the Viterbi HMM segmenter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CodeSwitchSpan {
    /// UTF-8 start byte offset in the input string.
    pub start: usize,
    /// UTF-8 exclusive end byte offset in the input string.
    pub end: usize,
    /// Predicted ISO-639-1 language code for this span.
    pub lang: String,
    /// Normalized confidence in `[0.0, 1.0]`.
    pub confidence: f64,
    /// Number of alphabetic word tokens in this span.
    pub token_count: usize,
}

struct ProfileDef {
    code: &'static str,
    allowed_non_ascii: &'static str,
    function_words: &'static str,
    lexicon: &'static str,
    core_ngrams: &'static str,
}

const PROFILES: &[ProfileDef] = &[
    ProfileDef {
        code: "en",
        allowed_non_ascii: "",
        function_words: "the and of to in is for that with this are from your not be have will local files without review welcome hello translate budget at on as was it he she they has his her their were there which by you we can please our my but when what all translator translation guide must may new if would could should where how why only wait an or do did does been being into over after before between through during about against such very more most much some any each other these those here then than so because while though although since until unless whether",
        lexicon: "quarterly report meeting deployment ready project system service support public housing proposal plan people work time year day week book water school family country question answer problem number letter information security privacy office manager team client process check status release build update change result document documents",
        core_ngrams: "_the the_ _and and_ tion ion_ _tha that _for _wit with _you _thi this _not _are _hav have _fro from _wil will ally_ _rev _bud _loc eady ment_ _dep eplo _mee eeti ting",
    },
    ProfileDef {
        code: "de",
        allowed_non_ascii: "äöüß",
        function_words: "der die das und ist ein eine für mit nicht sie auf von den des zu im dem werden oder alle sind war hat wird ich auch als an sich aus noch aber bei er zum zur dass nach sowie einer einem einen bitte um am hier unter wenn doch vom über dabei vor durch wie seit in es wir man nur kann sehr diese dieser haben wurde bereits immer wieder zwischen gegen ohne weil obwohl während",
        lexicon: "projekt quartalsbericht zahlen kontrolle prüfen wichtig dokument dokumente regierung vorschlag gesetz arbeit gesellschaft stadt jahr tage woche buch wasser schule familie frage antwort lösung sicherheit lokal speicher vertrag besprechung ergebnis zeit",
        core_ngrams: "sch_ _sch ung_ ung ein_ ich_ _der _die _das cht_ _ist _ein _mit _nicht _für _von _auf _und jekt_ _pro pro_ chen_ mün_ ünch",
    },
    ProfileDef {
        code: "fr",
        allowed_non_ascii: "àâæçéèêëîïôœùûüÿ",
        function_words: "le la les de des du et est pour dans une un avec pas que qui sur vous nous par aux ce ne son cette plus il elle au sont aujourd'hui mais tout leur comme fait entre sans aussi très bien encore toujours après avant chez sous contre donc quand pendant parce alors où même autre autres ces ses leurs tous toute toutes mon ma mes ton ta tes notre nos votre vos quoi dont lequel laquelle lesquels lesquelles depuis jusqu'à vers voici voilà oui non jamais rien personne chaque plusieurs quelque quelques peu beaucoup trop moins autant",
        lexicon: "veuillez vérifier documents confidentiels espace local gouvernement projet proposition loi travail société ville année jour semaine livre eau école famille question réponse sécurité traduction fichier rapport réunion budget temps système service",
        core_ngrams: "_les les_ _des des_ ent_ ion_ _que que_ ous_ eur_ _pou pour _dan dans _ave avec _est _une _pas _par _vou _nou",
    },
    ProfileDef {
        code: "es",
        allowed_non_ascii: "áéíóúüñ",
        function_words: "el la los las de del y en que es para con por una un uno unos unas no se su sus al como más está están pero lo esta este esto estos ese esa esos esas fue ha han había fueron son ser hay desde dos cuando sin todo muy años año días hoy ahora después hasta hacia según además aunque mientras siempre donde quien cual solo ya tiene tienen puede pueden hacer hace hizo dijo otro otra otros otras mismo misma mayor primer primera nuevo nueva estaba vamos voy vas va van sobre entre durante contra antes",
        lexicon: "gobierno ciudad proyecto vivienda recursos votación reunión anual documentos confidenciales revise por favor apoyo acuerdo trabajo sociedad libro agua escuela familia pregunta respuesta tiempo semana mañana tarde noche país personas problema servicio público explicó informe mejorar",
        core_ngrams: "_que que_ _los los_ _las las_ ción sión idad ent_ _est _con ado_ iendo _par para _por _del del_ _una _más _vam amos _mañ aña_ ñana",
    },
    ProfileDef {
        code: "it",
        allowed_non_ascii: "àèéìíîòóùú",
        function_words: "il lo la gli le di del della che è per con una un non sono nel nella anche suo questo dei degli si delle come dell più tra ma sulla questa dalla alla stato hanno dal quello nello così sempre dopo prima senza contro dove quando perché mentre molto tutto tutti questa questi queste ogni tutta tutte deve devono può possono entro fino dalla dalle dal dai dagli nella nelle nel nei negli sulla sulle sul sui sugli alla alle al ai agli delle dei questo quella quelli quelle molta molti molte poco alcuni alcune altro altra altri altre stesso nuova nuovo nuovi nuove oggi ieri domani ora adesso ancora già mai qui lì allora quindi infatti inoltre cioè oppure né o e ed si ci vi ne mi ti li lui lei io noi voi era erano sarà fare fa fatto",
        lexicon: "governo progetto legge lavoro società città anno giorno settimana libro acqua scuola famiglia domanda risposta tempo paese persone servizio pubblico riunione documenti riservati verifica locale regole sicurezza controllare membro venerdì squadra sistema",
        core_ngrams: "_che che_ ell_ zio_ _per per_ _gli gli_ ent_ ato_ ella_ _nel _del _non _con _una _son sono ezza_ mento _ogn ogni_ _dev deve_",
    },
    ProfileDef {
        code: "pt",
        allowed_non_ascii: "áâãàçéêíóôõú",
        function_words: "o a os as de do da dos das e em que para com não uma um por seu sua como mais na nos ao foi também são pela pelo quando tem pode entre aos muito mas ele esta ser até já ainda depois antes sem sobre onde porque embora hoje ontem amanhã agora todo toda todos todas este esta estes estas esse essa esses essas isto isso aquilo cada sempre nunca apenas ou nem bem bom boa pelos pelas num numa deste desta neste nesta eles elas nós você vocês meu minha nosso nossa deles delas há havia houve sido está estão estava foram será vai vão têm tinha devem deve fazer faz fez medidas novas novo nova",
        lexicon: "governo afirmou alteração metas económicas final ano trabalho sociedade cidade dia semana livro água escola família pergunta resposta tempo país pessoas serviço público projeto reunião documentos locais ministério anunciou apoiar empresas equipa ficheiros dispositivo segurança",
        core_ngrams: "ção_ ões_ _não não_ _que que_ _dos dos_ _das das_ ent_ _com _par para _uma _est _por _pel _mai _hoj hoje_ _apo apoi _med medi _emp empr",
    },
    ProfileDef {
        code: "nl",
        allowed_non_ascii: "áäéëíïóöúü",
        function_words: "de het een van en in is op te voor met niet dat die aan zijn ook maar om bij als hij werd wordt tot zich uit hun heeft naar deze door wat geen meer onder omdat toen waar wanneer terwijl zonder tegen over elk elke alle heel veel weinig sommige andere zelfde nieuw nieuwe vandaag gisteren morgen nu nog al nooit altijd hier daar dus want zodat hoewel tijdens tussen naast binnen buiten wij zij jullie mij ons uw haar hem hun dit iets niets iemand niemand moeten moet kan kunnen zullen zal willen wil",
        lexicon: "regering voorstel wet werk samenleving stad jaar dag week boek water school familie vraag antwoord tijd land mensen dienst publiek vergadering lokaal bestand bestanden rapport begroting controle lijst apparaat proces",
        core_ngrams: "_een een_ _van van_ _het het_ ing_ ijk_ oor_ aan_ _met _dat _die _zij zijn _voo voor _nie niet _wij",
    },
    ProfileDef {
        code: "pl",
        allowed_non_ascii: "ąćęłńóśźż",
        function_words: "i w na z do nie się jest to że dla przez oraz jak po od bez też aby będzie kiedy tylko jeszcze ten który która więc ma już był co więcej tak ale ich pod tego przy przed nad między bardzo gdzie każdy każda każde wszyscy wszystkie cały cała całe nowy nowa nowe dziś wczoraj jutro teraz zawsze nigdy tutaj tam ponieważ chociaż podczas oprócz wobec my wy oni one nasz nasze wasz",
        lexicon: "połączenie lokalnym serwerem zostało zakończone błędów rząd projekt ustawa praca społeczeństwo miasto rok dzień tydzień książka woda szkoła rodzina pytanie odpowiedź czas kraj ludzie usługa publiczna członek zespołu plik pliki bezpieczeństwo",
        core_ngrams: "_nie nie_ prz_ ycz_ eni_ ość_ owi_ rze_ _jes jest _któr _się się_ _prz _dla dla_",
    },
    ProfileDef {
        code: "fi",
        allowed_non_ascii: "äöå",
        function_words: "ja on oli ovat olivat että ei eivät kun niin myös voi mutta tai sen joka jotka kuin hän se tämä tämän kanssa vain vuonna jo mukaan sitä siinä ollut jos mitä mikä nyt ennen jälkeen tänään meidän me eikä tuli hyvin siis kuitenkin vielä olisi paljon varten hänelle jokainen jokaisen täytyy pitää tulee minä sinä te he nämä kaikki",
        lexicon: "tärkeä kysymys lähdemme yhdessä kävelylle uusi teksti hallitus esitys laki työ yhteiskunta kaupunki vuosi päivä viikko kirja vesi koulu perhe vastaus aika maa ihmiset julkinen palvelu tiimi jäsen tarkistaa turvallisuus paikalliset tiedostot",
        core_ngrams: "ssa_ ssä_ sta_ stä_ lla_ llä_ nen_ inen ksi_ ään_ ttu_ een_ aan_ ist_ tta_ ttä_ vat_ uus_ yys_ uks_ ais_ äis_ _täm tämä _uut uusi",
    },
    ProfileDef {
        code: "tr",
        allowed_non_ascii: "çğıöşüâîû",
        function_words: "bir bu ve ile da de ama için daha gibi çok sonra önce olan olarak ilk en kadar diğer yılında tarafından ancak her ne oldu var ya yok ise ben sen değil şu sadece ki göre o bunu akşam bugün yarın biz siz onlar benim senin onun bizim sizin kendi bütün tüm yeni şimdi dün burada orada nerede nasıl neden çünkü rağmen sırasında arasında karşı olmadan üzere gerekir edebilir",
        lexicon: "eve geliyorum lütfen beni bekle hükümet yasa tasarı iş toplum şehir yıl gün hafta kitap su okul aile soru cevap zaman ülke insanlar kamu hizmeti belge yerel dosya dosyalar ekip üyesi güvenlik",
        core_ngrams: "lar_ ler_ ları leri dan_ dır_ dir_ mış_ miş_ yor_ lık_ lik_ ını_ ında nin_ ının mak_ mek_ ede_ adı_ diğ_",
    },
    ProfileDef {
        code: "sv",
        allowed_non_ascii: "åäöé",
        function_words: "och det att en ett av för med som är var till inte han hon från på den de har blev vid jag också om kan efter år sin där så hade över hans dess under sedan mellan sitt ska skulle ville måste när hur vad alla några sina deras i varje vi ni dem oss vår vårt våra ny nya nytt nu här idag imorgon igår alltid aldrig innan hos mot genom utan",
        lexicon: "regeringen föreslog förslag förslaget skolor bättre resurser före sommaren elever bok läser tycker kollegor träffas stockholm nästa vecka arbete samhälle stad dag vatten skola familj fråga svar tid land människor medlem lokala filer säkerhet kontrollera",
        core_ngrams: "_för för_ _och och_ _ska ska_ het_ ing_ nde_ ett_ ern_ des_ lle_ ade_ ill_ _att att_ _int inte _ock ocks",
    },
    ProfileDef {
        code: "cs",
        allowed_non_ascii: "áčďéěíňóřšťúůýž",
        function_words: "a v na s z do o to k i po od za se si je jsou jako tak tento který která které podle ale pro byl byla bylo byly být bude roku roce jeho že ve při nebo již také když není mezi však než toto jsem jsme vám kde tam už až aby protože tedy má co může jiné jejich jak ze před pouze ke velmi například ani pak kteří právě více dnes všech ještě zde přesto jim celý každý každá každé všichni nové nový nová včera zítra nyní vždy nikdy my vy oni naše vaše bez proti",
        lexicon: "vláda schválila návrh zákona zlepšit přístup zdravotní péči všech krajích první vlak jede prahy práce společnost město rok den týden kniha voda škola rodina otázka odpověď čas země člen týmu soubory bezpečnost",
        core_ngrams: "ých_ ský_ ské_ ého_ ním_ ost_ ová_ pře_ při_ ání_ ení_ ích_ _kte kter _jsou jsou _byl",
    },
    ProfileDef {
        code: "id",
        allowed_non_ascii: "",
        function_words: "yang di dan ini itu dengan dari pada dalam untuk sebagai oleh atau juga ke adalah menjadi akan lebih tidak telah tahun sebuah merupakan karena ada dapat satu saat antara negara dunia dia saya kami mereka tersebut sudah masih sangat hanya setiap semua harus harusnya sebelum sesudah sekarang kemarin besok selalu tidak pernah sini sana tanpa terhadap kami kita kalian beliau",
        lexicon: "berangkat stasiun pukul enam pemerintah rancangan undang kerja masyarakat kota hari minggu buku air sekolah keluarga pertanyaan jawaban waktu orang layanan publik laporan lokal anggota tim berkas keamanan",
        core_ngrams: "nya_ kan_ _ber ber_ _men men_ _mem mem_ ang_ eng_ _per per_ _ter ter_ _pen pen_ aka_ gan_ _yan yang _den deng",
    },
    ProfileDef {
        code: "ca",
        allowed_non_ascii: "àçèéíïòóúü",
        function_words: "el la els les un una uns unes en al als del dels per que amb és de com però pel a ha es més va ser hi van seva s també aquest aquesta seus seves entre seu quan no des sobre molt fins són era fer després durant sense perquè hem abans demà aquests aquestes",
        lexicon: "govern explicar projecte millorar serveis públics estiu llibre comprar veïns inversió gran propers mesos treball societat ciutat any dia setmana aigua escola família pregunta resposta temps país documents locals revisar",
        core_ngrams: "_que que_ _els els_ ió_ _del del_ ent_ _amb amb_ tat_ ats_ _les les_ ny_ esde _aqu aque és_",
    },
    ProfileDef {
        code: "ro",
        allowed_non_ascii: "ăâîșțşţ",
        function_words: "și de la în cu din care este sau se nu pe un o pentru fost au mai să că al sa dintr dintre între prin după când lui ca dar până unde lor acest această ce era sunt acum foarte încă doar fiecare toți toate tot nou nouă azi ieri mâine mereu niciodată aici acolo undeva deci pentru că deși în timpul fără împotriva spre noi voi ei ele nostru noastră",
        lexicon: "aceasta carte citit guvern proiect lege muncă societate oraș an zi săptămână apă școală familie întrebare răspuns timp țară oameni serviciu public document local fișiere membru echipă securitate",
        core_ngrams: "are_ lor_ lui_ ului eri_ ste_ ței_ ție_ tor_ uri_ _din din_ _pen pent _în _și",
    },
    ProfileDef {
        code: "vi",
        allowed_non_ascii: "ăâđêôơưáàảãạắằẳẵặấầẩẫậéèẻẽẹếềểễệíìỉĩịóòỏõọốồổỗộớờởỡợúùủũụứừửữựýỳỷỹỵ",
        function_words: "là của đã một và có không các được trong cho với từ trên này khi đến những người như cũng về ra tôi anh năm để đó tại vào theo sẽ bằng nhưng chỉ sau làm phải mà thì hơn ông còn mỗi tất cả mới hôm nay hôm qua ngày mai bây giờ luôn không bao giờ đây đó trước sau ngoài giữa chống lại chúng tôi họ",
        lexicon: "đây câu bằng tiếng việt chính phủ dự án luật việc làm xã hội thành phố ngày tuần sách nước trường học gia đình câu hỏi trả lời thời gian đất nước dịch vụ công thành viên nhóm tệp bảo mật",
        core_ngrams: "như_ thư_ ươn_ ngư_ ường ang_ ông_ ới_ iệ_ _khô khôn _đượ được _ngư ngườ _nhữ nhữn",
    },
    ProfileDef {
        code: "da",
        allowed_non_ascii: "æøåé",
        function_words: "og er det en på til for med som at den de han har ikke i om fra skal var så men være når hvor hvis af blev blevet bliver havde været efter sig mig dig vores siger sagde ud ude uden mod imod gennem igennem gør gøre meget mere end endnu altså dog kun måske alligevel sådan børn hedder lille samt ifølge længere hvad nogle noget dansk danske danmark tilbage udvikling overhovedet netop arbejde arbejder regeringen samfund københavn spørgsmål hvornår vi disse inden i morgen her der andre ny nye nyt",
        lexicon: "folketinget enige forslag forslaget plan by år dag uge bog vand skole familie svar tid land mennesker offentlig service møde rapport kontrol lokal lokale dokumenter kontrollere morgen",
        core_ngrams: "hed_ heden skab_ blev_ bliver blevet havde_ været efter_ nogle_ noget_ uden_ imod_ gennem dansk_ siger_ sagde_ hedder længere sådan_ måske_ arbejde arbejder arbejd udvikl tilbage samfund ene_ ing_ ede_ ers_ køben",
    },
    ProfileDef {
        code: "no",
        allowed_non_ascii: "æøåéèêòóô",
        function_words: "og er det en på til for med som at den de han har ikke i om fra skal var så men være når hvor hvis av ble blitt blir hadde vært etter seg meg deg vår vårt våre dere sier fikk gikk lenge siste norsk norske norge hva noen noe uten imot gjennom igjennom gjør gjøre gjorde mye enn ennå bare kanskje likevel slik slike svært nå andre frå ikkje ein eit dei innen kjenner regjeringen tilbake utvikling arbeid arbeider samfunn oslo spørsmål vi disse før her der ny nye nytt",
        lexicon: "enig partier flere igjen reist by år dag uke bok vann skole familie svar tid land mennesker offentlig tjeneste møte rapport kontroll lokal lokale dokumenter kontrollere",
        core_ngrams: "het_ heten skap_ blir_ blitt_ hadde_ vært_ etter_ noen_ uten_ imot_ gjennom norsk_ norske sier_ siste_ ble_ gjerne gjør_ gjorde økt_ avgj arbeid arbeider utvikl tilbage samfunn ene_ ing_ ere_ ers_ oslo",
    },
    ProfileDef {
        code: "hr",
        allowed_non_ascii: "čćđšž",
        function_words: "i u je se na da za su od s a o koji koja koje kao što ili iz ne će biti bio bila to te po do sa nije već samo još ali kako kada sve može ove ovaj tako međutim također godine svaki svaka svako svi nove novo danas jučer sutra sada uvijek nikada ovdje ondje jer iako tijekom bez protiv mi vi oni naše vaše",
        lexicon: "vlada danas usvojila prijedlog zakona poboljšati pristup zdravstvenoj skrbi svim županijama rad društvo grad dan tjedan knjiga voda škola obitelj pitanje odgovor vrijeme zemlja ljudi član tima datoteke sigurnost",
        core_ngrams: "ije_ nje_ ost_ ati_ ova_ ima_ oji_ ali_ kao_ jed_ _pri prij _koj koji _nij nije",
    },
    ProfileDef {
        code: "sl",
        allowed_non_ascii: "čšž",
        function_words: "in je v na za da se so z s ki pa po od tudi kot ali bi ne ga bil bila bilo kar ter še pri do iz ko že če lahko med leta le ta to tem zelo vendar tega jih jim te pred vsak vsaka vsako vsi novo nova danes včeraj jutri zdaj vedno nikoli tukaj tam ker čeprav brez proti mi vi oni naše vaše",
        lexicon: "vlada danes sprejela predlog zakona izboljšal dostop zdravstvenega varstva vseh regijah delo družba mesto dan teden knjiga voda šola družina vprašanje odgovor čas država ljudje dokumente lokalne moramo preveriti dnem član ekipe datoteke varnost",
        core_ngrams: "pri_ nje_ anj_ ova_ sko_ ega_ ost_ eni_ lja_ ih_ _tud tudi _lah lahk",
    },
    ProfileDef {
        code: "sk",
        allowed_non_ascii: "áäčďéíĺľňóôŕšťúýž",
        function_words: "a v na s z do o to k i po od za sa si vo zo je som sú ako alebo keď podľa aj čo ktorý ktorá ktoré ktorí len nie bol bola bolo boli pre ešte môže však sme iba veľmi tiež kde viac pred medzi všetky tento táto toto pretože teda má majú bude budú napríklad dnes že ale už každý každá každé všetci nové nový nová včera zajtra teraz vždy nikdy tu tam my vy oni naše vaše bez proti",
        lexicon: "vláda schválila návrh zákona zlepšiť prístup zdravotnej starostlivosti všetkých krajoch práca spoločnosť mesto rok deň týždeň kniha voda škola rodina otázka odpoveď čas krajina ľudia člen tímu súbory bezpečnosť",
        core_ngrams: "ých_ ého_ nie_ ova_ ost_ pre_ kto_ rov_ ský_ ami_ _ktor ktor _všet všet _tiež tiež",
    },
    ProfileDef {
        code: "hu",
        allowed_non_ascii: "áéíóöőúüű",
        function_words: "a az és hogy nem is egy van volt meg de ez még el ki csak már mint vagy azt be fel nagy lesz kell után szerint amely pedig sem így több majd ha akkor olyan minden mert voltak ezt lehet között két új ma tegnap holnap most mindig soha itt ott ahol mikor miért bár alatt nélkül ellen mi ti ők miénk tiétek",
        lexicon: "kormány ma elfogadta törvényjavaslatot amely javítja egészségügyi ellátáshoz való hozzáférést minden megyében munka társadalom város év nap hét könyv víz iskola család kérdés válasz idő ország emberek csapat tagja fájlok biztonság",
        core_ngrams: "sze_ ett_ meg_ ele_ ség_ nek_ ban_ ben_ tás_ ogy_ _hog hogy _nem nem_ _egy egy_",
    },
    ProfileDef {
        code: "et",
        allowed_non_ascii: "äöõüšž",
        function_words: "ja on ei et ta see oli kui ka mis ning aga või ma oma tema siis nii veel juba kes seda selle nad pole olnud kuid aasta sest ole välja üle pärast mida kõik ainult iga igaüks kõik uus täna eile homme praegu alati kunagi siin seal kus kuidas miks kuigi ilma vastu meie teie nemad",
        lexicon: "valitsus kiitis täna heaks seaduseelnõu parandab juurdepääsu tervishoiule kõigis maakondades oluline töö ühiskond linn päev nädal raamat vesi kool pere küsimus vastus aeg riik inimesed meeskonnaliige failid turvalisuse",
        core_ngrams: "ist_ ele_ use_ mis_ tud_ aks_ ine_ lik_ sse_ ega_ _kui kui_ _nin ning _sel sell",
    },
    ProfileDef {
        code: "lv",
        allowed_non_ascii: "āčēģīķļņšūž",
        function_words: "un ir ar no par ka kas uz to lai bet arī kā vai nav ne tā pēc bija gada es viņš viņa pie tas šo jau tikai ļoti kur var būt savu līdz kad nekā tiek katrs katra visi jauns jauna šodien vakar rīt tagad vienmēr nekad šeit tur kāpēc lai gan bez pret mēs jūs viņi mūsu jūsu",
        lexicon: "valdība šodien apstiprināja likumprojektu uzlabos piekļuvi veselības aprūpei visos novados svarīgi darbs sabiedrība pilsēta diena nedēļa grāmata ūdens skola ģimene jautājums atbilde laiks valsts cilvēki komandas faili drošības",
        core_ngrams: "ība_ ies_ ana_ iem_ tie_ šan_ umu_ iju_ ais_ iet_ _val vald _bija bija _bet bet_",
    },
    ProfileDef {
        code: "lt",
        allowed_non_ascii: "ąčęėįšųūž",
        function_words: "ir yra kad į su iš tai bet ar kaip jo jos buvo taip pat nuo per po apie prie ne o tik dar jau kai kurie kuris metų gali būti arba nes už jie mes savo kiekvienas kiekviena visi naujas nauja šiandien vakar rytoj dabar visada niekada čia ten kur kodėl nors be prieš jūs mūsų jūsų",
        lexicon: "vyriausybė šiandien patvirtino įstatymo projektą pagerins sveikatos priežiūros prieinamumą visose apskrityse svarbu darbas visuomenė miestas diena savaitė knyga vanduo mokykla šeima klausimas atsakymas laikas šalis žmonės komandos failai saugumo",
        core_ngrams: "ini_ aus_ ijo_ imo_ uos_ tis_ iau_ kai_ yra_ pri_ _kad kad_ _buv buvo _tai taip",
    },
    ProfileDef {
        code: "af",
        allowed_non_ascii: "áäéèêëíîïóôöúûü",
        function_words: "die van het is en in nie vir hy sy sal word deur hulle jy ek se hierdie baie dié ook maar omdat as toe daar waar vandag gister môre ons julle haar hom dit wat geen nog al elke alle nuwe nou altyd nooit hier waarom hoewel sonder teen",
        lexicon: "regering wetsontwerp goedgekeur besluit verander pers gesê werk samelewing stad jaar dag week boek water skool familie vraag antwoord tyd land mense diens lêers spanlid veiligheid",
        core_ngrams: "_die die_ _nie nie_ _vir vir_ _hul hull eur_ ies_ aar_ lik_ oor_ ver_ _van _het het_ _ges gesê",
    },
    ProfileDef {
        code: "is",
        allowed_non_ascii: "áðéíóúýþæö",
        function_words: "og að í er á sem til við um það var með af fyrir ekki en hann því frá hefur eru þess þar hún eftir þá þeir verið sér upp hafa þegar eða voru þau allir allt einnig dag hver nýr nýtt í dag gær morgun núna alltaf aldrei hér hvar hvernig þó án gegn við þið",
        lexicon: "ríkisstjórnin samþykkti frumvarpið bæta aðgengi heilbrigðisþjónustu auðvelt vinna samfélag borg ár vika bók vatn skóli fjölskylda spurning svar tími land fólk skrár liðsmaður öryggis",
        core_ngrams: "inn_ sem_ _það það_ rir_ nar_ ega_ ður_ fyr_ ein_ til_ _ekki ekki _fyr fyri _ver veri _þei _sam",
    },
    ProfileDef {
        code: "gl",
        allowed_non_ascii: "áéíóúüñ",
        function_words: "o a os as e de do da dos das en con non unha un unhas uns súa súas seu seus máis tamén son pola polo polas polos cando ten teñen moi el ela dun dunha coa co coas cos xa ou ata sen foron nas nos pero onde despois aínda agora hoxe sempre mesmo moito moita antes estes estas temos cada todo toda todos todas novo nova novos novas onte mañá nunca aquí alí mentres senón porque aínda que",
        lexicon: "xunta presentou novo proxecto colaboración entidades locais porque mellora servizo traballo sociedade cidade ano día semana libro auga escola familia pregunta resposta tempo país persoas concello galego mañá revisar documentos ficheiros membro equipo seguridade",
        core_ngrams: "ción_ _que que_ _dos dos_ _das das_ ent_ _con _par unha_ _unh xer_ ión_ nha_ ñas_ _non non_ _tam tamé _hox hoxe",
    },
];

// Independent calibration set (3 diverse sentences/clauses per profile = 84 items)
// used solely to compute empirical split-conformal quantiles q_{1-alpha}.
const CALIBRATION_SET: &[(&str, &str)] = &[
    ("en", "Please check the local document before sharing it."),
    ("en", "We should update our project files tomorrow morning."),
    (
        "en",
        "Where can your team review the new translation guide?",
    ),
    (
        "de",
        "Wir müssen diese wichtigen Dokumente heute lokal prüfen.",
    ),
    ("de", "Bitte senden Sie den neuen Bericht ohne Verzögerung."),
    (
        "de",
        "Kann das Team den Vorschlag vor Freitag kontrollieren?",
    ),
    (
        "fr",
        "Nous devons vérifier ce rapport localement avant demain.",
    ),
    (
        "fr",
        "Vous pouvez consulter tous les fichiers dans votre dossier.",
    ),
    (
        "fr",
        "Cette nouvelle proposition améliore le service pour tous.",
    ),
    (
        "es",
        "Debemos revisar estos documentos locales antes de mañana.",
    ),
    (
        "es",
        "El nuevo informe explica cómo mejorar el servicio público.",
    ),
    (
        "es",
        "Los equipos trabajan juntos para terminar la reunión hoy.",
    ),
    (
        "it",
        "Dobbiamo controllare questi documenti locali prima di domani.",
    ),
    (
        "it",
        "Il nuovo progetto migliora i servizi per tutte le famiglie.",
    ),
    (
        "it",
        "Questa relazione spiega come verificare i dati sul posto.",
    ),
    (
        "pt",
        "Devemos rever estes documentos locais antes de amanhã.",
    ),
    (
        "pt",
        "O novo relatório explica como melhorar o serviço público.",
    ),
    (
        "pt",
        "As equipas trabalham juntas para concluir a reunião hoje.",
    ),
    (
        "nl",
        "Wij moeten deze lokale bestanden vandaag nog controleren.",
    ),
    (
        "nl",
        "Het nieuwe voorstel verbetert de toegang voor iedereen.",
    ),
    (
        "nl",
        "Kunnen zij het rapport voor de vergadering bespreken?",
    ),
    ("pl", "Musimy sprawdzić te lokalne dokumenty przed jutrem."),
    ("pl", "Nowy projekt ustawy poprawi dostęp do usług w kraju."),
    (
        "pl",
        "Czy zespół może przejrzeć ten raport przed spotkaniem?",
    ),
    (
        "fi",
        "Meidän täytyy tarkistaa nämä paikalliset tiedostot tänään.",
    ),
    (
        "fi",
        "Uusi ehdotus parantaa palvelujen saatavuutta kaikissa kunnissa.",
    ),
    (
        "fi",
        "Voimmeko keskustella tästä kysymyksestä vielä ennen iltaa?",
    ),
    (
        "tr",
        "Bu yerel belgeleri yarından önce dikkatle incelemeliyiz.",
    ),
    (
        "tr",
        "Yeni yasa tasarısı tüm bölgelerde hizmetleri iyileştirecek.",
    ),
    (
        "tr",
        "Toplantıdan önce raporu birlikte kontrol edebilir miyiz?",
    ),
    (
        "sv",
        "Vi måste kontrollera dessa lokala dokument före imorgon.",
    ),
    (
        "sv",
        "Det nya förslaget förbättrar stödet för alla skolor i landet.",
    ),
    (
        "sv",
        "Kan kollegorna diskutera den här rapporten nästa vecka?",
    ),
    (
        "cs",
        "Musíme tyto místní dokumenty zkontrolovat před zítřkem.",
    ),
    (
        "cs",
        "Nový návrh zákona zlepší služby pro občany ve všech krajích.",
    ),
    (
        "cs",
        "Můžeme zprávu společně projednat ještě před jednáním?",
    ),
    (
        "id",
        "Kami harus memeriksa dokumen lokal ini sebelum besok.",
    ),
    (
        "id",
        "Rancangan baru tersebut akan meningkatkan layanan di negara ini.",
    ),
    ("id", "Apakah tim dapat meninjau laporan itu sebelum rapat?"),
    (
        "ca",
        "Hem de revisar aquests documents locals abans de demà.",
    ),
    (
        "ca",
        "El nou projecte millorarà els serveis públics a totes les ciutats.",
    ),
    (
        "ca",
        "Els equips poden comentar l'informe abans de la reunió.",
    ),
    (
        "ro",
        "Trebuie să verificăm aceste documente locale înainte de mâine.",
    ),
    (
        "ro",
        "Noul proiect va îmbunătăți accesul la servicii pentru toți.",
    ),
    (
        "ro",
        "Putem discuta raportul împreună înainte de ședința de azi?",
    ),
    (
        "vi",
        "Chúng tôi phải kiểm tra các tài liệu nội bộ này trước ngày mai.",
    ),
    (
        "vi",
        "Dự án mới này sẽ cải thiện dịch vụ công cho mọi người dân.",
    ),
    (
        "vi",
        "Nhóm có thể xem xét báo cáo trước cuộc họp hôm nay không?",
    ),
    (
        "da",
        "Vi skal kontrollere disse lokale dokumenter inden i morgen.",
    ),
    (
        "da",
        "Det nye forslag forbedrer arbejdet i samfundet efter mødet.",
    ),
    ("da", "Det er ikke en god dag for os i dag."),
    (
        "no",
        "Vi må kontrollere disse lokale dokumentene før i morgen.",
    ),
    (
        "no",
        "Det nye forslaget forbedrer arbeidet i samfunnet etter møtet.",
    ),
    ("no", "Det er ikke en god dag for oss i dag."),
    ("hr", "Moramo provjeriti ove lokalne dokumente prije sutra."),
    (
        "hr",
        "Novi prijedlog zakona poboljšat će pristup uslugama u zemlji.",
    ),
    (
        "hr",
        "Možemo li zajedno pregledati izvješće prije sastanka?",
    ),
    (
        "sl",
        "Te lokalne dokumente moramo preveriti pred jutrišnjim dnem.",
    ),
    (
        "sl",
        "Novi predlog zakona bo izboljšal dostop do storitev v regijah.",
    ),
    ("sl", "Ali lahko poročilo pregledamo skupaj pred sestankom?"),
    (
        "sk",
        "Tieto miestne dokumenty musíme skontrolovať pred zajtrajškom.",
    ),
    (
        "sk",
        "Nový návrh zákona zlepší služby pre všetkých občanov v krajoch.",
    ),
    (
        "sk",
        "Môžeme túto správu spoločne prerokovať pred stretnutím?",
    ),
    (
        "hu",
        "Holnap előtt ellenőriznünk kell ezeket a helyi dokumentumokat.",
    ),
    (
        "hu",
        "Az új törvényjavaslat minden megyében javítja a szolgáltatásokat.",
    ),
    (
        "hu",
        "Át tudjuk nézni a jelentést közösen a megbeszélés előtt?",
    ),
    (
        "et",
        "Peame need kohalikud dokumendid enne homset üle kontrollima.",
    ),
    (
        "et",
        "Uus eelnõu parandab teenuste kättesaadavust kõigis maakondades.",
    ),
    ("et", "Kas saame aruande koos enne kohtumist üle vaadata?"),
    (
        "lv",
        "Mums šie vietējie dokumenti jāpārbauda pirms rītdienas.",
    ),
    (
        "lv",
        "Jaunais likumprojekts uzlabos pakalpojumu pieejamību visos novados.",
    ),
    ("lv", "Vai komanda var pārskatīt ziņojumu pirms sanāksmes?"),
    (
        "lt",
        "Šiuos vietinius dokumentus turime patikrinti iki rytojaus.",
    ),
    (
        "lt",
        "Naujas įstatymo projektas pagerins paslaugų prieinamumą šalyje.",
    ),
    (
        "lt",
        "Ar komanda gali peržiūrėti ataskaitą prieš susitikimą?",
    ),
    (
        "af",
        "Ons moet hierdie plaaslike dokumente voor môre nagaan.",
    ),
    (
        "af",
        "Die nuwe wetsontwerp sal nie sonder steun goedgekeur word nie.",
    ),
    (
        "af",
        "Hulle het vandag gesê dat die verslag baie belangrik is.",
    ),
    (
        "is",
        "Við þurfum að skoða þessi staðbundnu skjöl fyrir morgundaginn.",
    ),
    (
        "is",
        "Nýja frumvarpið mun bæta aðgengi að þjónustu fyrir alla.",
    ),
    ("is", "Þeir sögðu í dag að þetta væri mjög mikilvægt mál."),
    (
        "gl",
        "Temos que revisar estes documentos locais antes de mañá.",
    ),
    (
        "gl",
        "O novo proxecto mellorará os servizos públicos coa axuda local.",
    ),
    (
        "gl",
        "Os equipos poden falar hoxe mesmo sobre o novo traballo.",
    ),
    // Realistic short/shared boundary calibration clauses across close pairs.
    ("da", "Det er ikke så godt som vi tror."),
    ("no", "Det er ikke så godt som vi tror."),
    ("no", "Vi har ikke tid til det her i dag."),
    ("da", "Vi har ikke tid til det her i dag."),
    ("da", "Hun kan ikke se den nye bok her."),
    ("no", "Hun kan ikke se den nye bok her."),
    ("cs", "Je to dobrý plán pro všechny lidi."),
    ("sk", "Je to dobrý plán pro všechny lidi."),
    ("hr", "To je važan dan za sve nas ovdje."),
    ("sl", "To je važan dan za sve nas ovdje."),
    ("da", "Kan hun se om det er den rette vej i dag?"),
    ("no", "Kan hun se om det er den rette vej i dag?"),
    ("cs", "Ten nový návrh může být velmi užitečný."),
    ("sk", "Ten nový návrh môže byť veľmi užitečný."),
    ("da", "Vi kan ikke se den nye plan her."),
    ("no", "Vi kan ikke se den nye plan her."),
    ("da", "Det er en god dag på jobb i dag."),
    ("no", "Det er en god dag på jobb i dag."),
    ("hr", "Ovo je dobar plan za sve nas."),
    ("sl", "Ovo je dobar plan za sve nas."),
];

struct LanguageModel {
    word_weights: HashMap<&'static str, [f64; N_LANGS]>,
    ngram_llr: HashMap<String, [f64; N_LANGS]>,
    allowed_non_ascii: [HashSet<char>; N_LANGS],
    all_known_non_ascii: HashSet<char>,
    calibration_residuals: Vec<f64>,
}

static MODEL: OnceLock<LanguageModel> = OnceLock::new();

fn model() -> &'static LanguageModel {
    MODEL.get_or_init(LanguageModel::build)
}

fn push_padded_ngrams<F>(word: &str, mut cb: F)
where
    F: FnMut(usize, &str),
{
    let mut padded = String::with_capacity(word.len() + 2);
    padded.push('_');
    padded.push_str(word);
    padded.push('_');
    let chars: Vec<(usize, char)> = padded.char_indices().collect();
    for n in [2usize, 3, 4] {
        if chars.len() < n {
            continue;
        }
        for i in 0..=chars.len() - n {
            let start = chars[i].0;
            let end = if i + n == chars.len() {
                padded.len()
            } else {
                chars[i + n].0
            };
            cb(n, &padded[start..end]);
        }
    }
}

impl LanguageModel {
    fn build() -> Self {
        let mut word_raw: HashMap<&'static str, [f64; N_LANGS]> = HashMap::new();
        let mut ngram_counts: HashMap<String, [f64; N_LANGS]> = HashMap::new();
        let mut lang_ngram_mass = [0.0f64; N_LANGS];
        let mut allowed_non_ascii: [HashSet<char>; N_LANGS] =
            std::array::from_fn(|_| HashSet::new());
        let mut all_known_non_ascii = HashSet::new();

        for (idx, prof) in PROFILES.iter().enumerate() {
            for c in prof.allowed_non_ascii.chars() {
                allowed_non_ascii[idx].insert(c);
                all_known_non_ascii.insert(c);
            }

            for w in prof.function_words.split_ascii_whitespace() {
                let entry = word_raw.entry(w).or_insert([0.0; N_LANGS]);
                if entry[idx] < 1.0 {
                    entry[idx] = 1.0;
                }
                push_padded_ngrams(w, |n, gram| {
                    let wt = match n {
                        2 => 1.2,
                        3 => 1.6,
                        _ => 1.9,
                    };
                    let e = ngram_counts
                        .entry(gram.to_owned())
                        .or_insert([0.0; N_LANGS]);
                    e[idx] += wt;
                    lang_ngram_mass[idx] += wt;
                });
            }

            for w in prof.lexicon.split_ascii_whitespace() {
                let entry = word_raw.entry(w).or_insert([0.0; N_LANGS]);
                if entry[idx] < 0.45 {
                    entry[idx] = 0.45;
                }
                push_padded_ngrams(w, |n, gram| {
                    let wt = match n {
                        2 => 0.9,
                        3 => 1.2,
                        _ => 1.4,
                    };
                    let e = ngram_counts
                        .entry(gram.to_owned())
                        .or_insert([0.0; N_LANGS]);
                    e[idx] += wt;
                    lang_ngram_mass[idx] += wt;
                });
            }

            for g in prof.core_ngrams.split_ascii_whitespace() {
                let e = ngram_counts.entry(g.to_owned()).or_insert([0.0; N_LANGS]);
                e[idx] += 3.2;
                lang_ngram_mass[idx] += 3.2;
            }
        }

        // Convert raw word presence into IDF-weighted scores.
        let mut word_weights = HashMap::with_capacity(word_raw.len());
        for (w, presence) in word_raw {
            let df = presence.iter().filter(|&&v| v > 0.0).count() as f64;
            let idf = ((N_LANGS as f64 + 1.0) / (df + 0.5)).ln();
            let mut weights = [0.0f64; N_LANGS];
            for i in 0..N_LANGS {
                if presence[i] > 0.0 {
                    weights[i] = presence[i] * idf;
                }
            }
            word_weights.insert(w, weights);
        }

        // Compute Dirichlet-smoothed Multinomial log-likelihood ratios over 2-4-grams.
        let total_mass: f64 = lang_ngram_mass.iter().sum();
        let vocab_size = ngram_counts.len().max(1) as f64;
        let bg_beta = 0.5;
        let dirichlet_alpha = 320.0;

        let mut ngram_llr = HashMap::with_capacity(ngram_counts.len());

        for (gram, counts) in ngram_counts {
            let char_len = gram.chars().count();
            let sum_g: f64 = counts.iter().sum();
            let p_univ = (sum_g + bg_beta) / (total_mass + bg_beta * vocab_size);
            let order_scale = match char_len {
                2 => 0.42,
                3 => 0.68,
                _ => 0.85,
            };
            let mut llrs = [0.0f64; N_LANGS];
            for i in 0..N_LANGS {
                let p_lang =
                    (counts[i] + dirichlet_alpha * p_univ) / (lang_ngram_mass[i] + dirichlet_alpha);
                let ratio = (p_lang / p_univ).ln();
                // Positive evidence is clipped; absence penalty stays mild to protect
                // valid open-class loanwords while separating close relatives.
                let val = if counts[i] > 0.0 {
                    ratio.clamp(-0.3, 2.5)
                } else {
                    (ratio * 0.20).clamp(-0.38, 0.0)
                };
                llrs[i] = val * order_scale;
            }
            ngram_llr.insert(gram, llrs);
        }

        let mut lm = Self {
            word_weights,
            ngram_llr,
            allowed_non_ascii,
            all_known_non_ascii,
            calibration_residuals: Vec::new(),
        };

        // Compute empirical split-conformal LAC nonconformity scores on the calibration set:
        // s(x, y) = 1 - p_y(x). Easy rank-1 samples sit near 0; 50/50 ties sit near ~0.5..0.6.
        let mut residuals = Vec::with_capacity(CALIBRATION_SET.len());
        for &(true_lang, sample) in CALIBRATION_SET {
            if let Some(true_idx) = PROFILES.iter().position(|p| p.code == true_lang) {
                let features = lm.score_text(sample);
                let probs = softmax_probs(&features.logits);
                let score = (1.0 - probs[true_idx]).clamp(0.0, 1.0);
                residuals.push(score);
            }
        }
        residuals.sort_by(f64::total_cmp);
        lm.calibration_residuals = residuals;
        lm
    }
}

#[derive(Debug, Clone)]
struct AlphaToken {
    start: usize,
    end: usize,
    lower: String,
    capital_initial: bool,
    mid_sentence: bool,
    internal_mixed_case: bool,
}

struct TextFeatures {
    logits: [f64; N_LANGS],
    open_set_energy: f64,
    is_ood: bool,
    latin_chars: usize,
}

fn extract_alpha_tokens(text: &str) -> Vec<AlphaToken> {
    let mut tokens = Vec::new();
    let mut after_punct = true;

    for (byte_idx, seg) in text.split_word_bound_indices() {
        let has_alpha = seg.chars().any(char::is_alphabetic);
        if !has_alpha {
            if seg
                .chars()
                .any(|c| matches!(c, '.' | '!' | '?' | '\n' | ';'))
            {
                after_punct = true;
            }
            continue;
        }
        let end = byte_idx + seg.len();
        let mut chars = seg.chars();
        let first_is_upper = chars.next().is_some_and(char::is_uppercase);
        let has_mid_upper = chars.any(char::is_uppercase);
        let has_lower = seg.chars().any(char::is_lowercase);
        let internal_mixed_case = has_mid_upper && has_lower && !first_is_upper
            || (first_is_upper && has_mid_upper && has_lower);

        let lower = normalize_lower_alpha(seg);
        if lower.is_empty() {
            continue;
        }

        tokens.push(AlphaToken {
            start: byte_idx,
            end,
            lower,
            capital_initial: first_is_upper && !has_mid_upper,
            mid_sentence: !after_punct,
            internal_mixed_case,
        });
        after_punct = false;
    }
    tokens
}

fn normalize_lower_alpha(seg: &str) -> String {
    let mut out = String::with_capacity(seg.len());
    for c in seg.chars() {
        if c.is_alphabetic() {
            for lc in c.to_lowercase() {
                if lc != '\u{0307}' {
                    out.push(lc);
                }
            }
        } else if matches!(c, '\'' | '’' | '-') && !out.is_empty() {
            out.push('\'');
        }
    }
    while out.ends_with('\'') {
        out.pop();
    }
    out
}

fn token_subparts(token: &str) -> Vec<&str> {
    if !token.contains('\'') {
        return vec![token];
    }
    let mut parts = vec![token];
    for piece in token.split('\'') {
        if !piece.is_empty() {
            parts.push(piece);
        }
    }
    parts
}

impl LanguageModel {
    fn score_text(&self, input: &str) -> TextFeatures {
        let end = input
            .char_indices()
            .nth(4096)
            .map_or(input.len(), |(i, _)| i);
        let text = &input[..end];
        let tokens = extract_alpha_tokens(text);
        let latin_chars: usize = tokens
            .iter()
            .map(|t| t.lower.chars().filter(|c| c.is_alphabetic()).count())
            .sum();

        if latin_chars < MIN_LATIN_CHARS || tokens.is_empty() {
            return TextFeatures {
                logits: [-4.0; N_LANGS],
                open_set_energy: 4.0,
                is_ood: true,
                latin_chars,
            };
        }

        // Degenerate single-token repetition check (e.g. "the ".repeat(60), "Ääni ".repeat(50)).
        let mut unique_words: HashSet<&str> = HashSet::new();
        let mut unique_word_list: Vec<&str> = Vec::new();
        let mut mixed_case_tokens = 0usize;
        for tok in &tokens {
            if tok.internal_mixed_case {
                mixed_case_tokens += 1;
            }
            if unique_words.insert(tok.lower.as_str()) {
                unique_word_list.push(tok.lower.as_str());
            }
        }

        if tokens.len() >= 4 && unique_word_list.len() < 2 {
            return TextFeatures {
                logits: [-3.5; N_LANGS],
                open_set_energy: 3.5,
                is_ood: true,
                latin_chars,
            };
        }

        let mut word_acc = [0.0f64; N_LANGS];
        let mut word_hits = [0usize; N_LANGS];
        let mut ngram_acc = [0.0f64; N_LANGS];
        let mut seen_ngrams: HashSet<String> = HashSet::new();
        let mut total_bigrams = 0usize;
        let mut unseen_bigrams = 0usize;
        let mut total_trigrams = 0usize;
        let mut unseen_trigrams = 0usize;
        let mut universal_foreign_chars = 0usize;
        let mut non_ascii_words: Vec<&str> = Vec::new();

        for &word in &unique_word_list {
            let mut has_non_ascii = false;
            for c in word.chars() {
                if c.is_alphabetic() && !c.is_ascii() {
                    has_non_ascii = true;
                    if !self.all_known_non_ascii.contains(&c) {
                        universal_foreign_chars += 1;
                    }
                }
            }
            if has_non_ascii {
                non_ascii_words.push(word);
            }

            let mut matched_part = false;
            for part in token_subparts(word) {
                if let Some(w_vec) = self.word_weights.get(part) {
                    for i in 0..N_LANGS {
                        if w_vec[i] > 0.0 {
                            word_acc[i] += w_vec[i];
                            if w_vec[i] >= 1.2 || part.chars().count() >= 2 {
                                word_hits[i] += 1;
                            }
                        }
                    }
                    matched_part = true;
                }
                if matched_part && part == word {
                    break;
                }
            }

            // Extract boundary-padded character 2-4-grams per unique alphabetic piece.
            let clean_word: String = word.chars().filter(|c| c.is_alphabetic()).collect();
            if clean_word.is_empty() {
                continue;
            }
            push_padded_ngrams(&clean_word, |n, gram| {
                if !seen_ngrams.insert(gram.to_owned()) {
                    return;
                }
                if n == 2 && gram.is_ascii() {
                    total_bigrams += 1;
                } else if n == 3 {
                    total_trigrams += 1;
                }
                if let Some(g_vec) = self.ngram_llr.get(gram) {
                    for i in 0..N_LANGS {
                        ngram_acc[i] += g_vec[i];
                    }
                } else if n == 2 && gram.is_ascii() {
                    unseen_bigrams += 1;
                } else if n == 3 {
                    unseen_trigrams += 1;
                }
            });
        }

        // Sublinear length normalization keeps logit scales comparable across
        // short clauses (4-6 words) and multi-sentence passages (50+ words).
        let word_denom = (unique_word_list.len() as f64 + 1.5).sqrt();
        let gram_denom = (seen_ngrams.len().max(1) as f64 + 6.0).sqrt();

        let unseen_bi_rate = if total_bigrams > 0 {
            unseen_bigrams as f64 / total_bigrams as f64
        } else {
            0.0
        };
        let unseen_tri_rate = if total_trigrams > 0 {
            unseen_trigrams as f64 / total_trigrams as f64
        } else {
            0.0
        };

        let mut logits = [0.0f64; N_LANGS];
        for i in 0..N_LANGS {
            let w_score = word_acc[i] / word_denom;
            let g_score = ngram_acc[i] / gram_denom;
            let mut raw = 1.45 * w_score + 1.15 * g_score;

            // Out-of-alphabet word penalties prevent close relatives (cs/sk, pt/es/gl, is/da/no)
            // from being claimed by a neighbor that never writes those letters.
            let outside_count = non_ascii_words
                .iter()
                .filter(|word| {
                    word.chars().any(|c| {
                        c.is_alphabetic()
                            && !c.is_ascii()
                            && !self.allowed_non_ascii[i].contains(&c)
                    })
                })
                .take(4)
                .count();
            if outside_count >= 2 && word_hits[i] < 4 {
                raw -= 1.8 * outside_count as f64;
            } else if outside_count > 0 {
                raw -= 0.48 * outside_count as f64;
            }

            // Universal OOD penalties for unattested 2-grams/3-grams or non-inventory letters.
            raw -= 2.6 * unseen_bi_rate + 0.35 * unseen_tri_rate;
            if universal_foreign_chars > 0 {
                raw -= 2.2 * universal_foreign_chars as f64;
            }
            if mixed_case_tokens == tokens.len() && tokens.len() <= 2 && word_hits[i] == 0 {
                // Base64 / camelCase code tokens like "SGVsbG8=".
                raw -= 3.0;
            }
            logits[i] = raw;
        }

        let energy = helmholtz_energy(&logits);
        let max_logit = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let max_hits = word_hits.iter().copied().max().unwrap_or(0);
        let hit_density = max_hits as f64 / unique_word_list.len().max(1) as f64;

        // Open-set OOD rejection:
        // Reject when energy is high (weak overall generative fit), or when bigrams/trigrams
        // are unattested, or when universal non-inventory letters appear, or when a multi-word
        // input has low lexical grounding against every known profile.
        // Exception: short all-function-word ties (e.g. "la de la de la de") with 100% known
        // tokens and zero unseen bigrams stay in-distribution as Ambiguous sets.
        let is_short_function_tie = unique_word_list.len() >= 2
            && max_hits >= 2
            && hit_density >= 0.75
            && unseen_bi_rate == 0.0
            && universal_foreign_chars == 0
            && max_logit > 0.5;
        let is_ood = !is_short_function_tie
            && (energy > OOD_ENERGY_THRESHOLD
                || max_logit < 1.2
                || unseen_bi_rate > 0.34
                || (unseen_bi_rate > 0.22 && max_logit < 5.0)
                || (universal_foreign_chars >= 2)
                || (unique_word_list.len() >= 5 && max_hits == 0 && max_logit < 4.5)
                || (unique_word_list.len() >= 4 && hit_density < 0.14 && max_logit < 3.0)
                || (mixed_case_tokens == tokens.len() && max_hits == 0));

        TextFeatures {
            logits,
            open_set_energy: energy,
            is_ood,
            latin_chars,
        }
    }
}

fn helmholtz_energy(logits: &[f64; N_LANGS]) -> f64 {
    let max_l = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mean_exp: f64 = logits
        .iter()
        .map(|&l| ((l - max_l) / ENERGY_TEMP).exp())
        .sum::<f64>()
        / N_LANGS as f64;
    -ENERGY_TEMP * ((max_l / ENERGY_TEMP) + mean_exp.ln())
}

fn softmax_probs(logits: &[f64; N_LANGS]) -> [f64; N_LANGS] {
    let max_l = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let mut probs = [0.0f64; N_LANGS];
    let mut sum = 0.0;
    for i in 0..N_LANGS {
        let e = ((logits[i] - max_l) / SOFTMAX_TEMP).exp();
        probs[i] = e;
        sum += e;
    }
    if sum > 0.0 {
        for p in &mut probs {
            *p /= sum;
        }
    }
    probs
}

/// Empirical split-conformal quantile `q_{1 - alpha}` over nonconformity scores `1 - p_y(x)`.
pub fn calibrated_quantile(alpha: f64) -> f64 {
    let lm = model();
    let a = if alpha.is_finite() {
        alpha.clamp(0.005, 0.995)
    } else {
        DEFAULT_CONFORMAL_ALPHA
    };
    let n = lm.calibration_residuals.len();
    if n == 0 {
        return 0.65;
    }
    let rank = ((n as f64 + 1.0) * (1.0 - a)).ceil() as usize;
    let idx = rank.clamp(1, n) - 1;
    lm.calibration_residuals[idx]
}

/// Returns sorted `(lang, score)` descending across all 28 profiled Latin languages.
pub fn latin_log_scores(text: &str) -> Vec<(&'static str, f64)> {
    let lm = model();
    let feat = lm.score_text(text);
    let mut scored: Vec<(&'static str, f64)> = PROFILES
        .iter()
        .enumerate()
        .map(|(i, p)| {
            // Shift to non-negative evidence scale for backward-compatible consumers
            // while preserving exact relative ordering and differences.
            let val = if feat.is_ood && feat.logits[i] < 0.5 {
                0.0
            } else {
                (feat.logits[i] + 1.0).max(0.0)
            };
            (p.code, val)
        })
        .collect();
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored
}

/// Computes a split-conformal open-set prediction using `DEFAULT_CONFORMAL_ALPHA` (`0.10`).
pub fn conformal_predict(text: &str) -> ConformalPrediction {
    conformal_predict_alpha(text, DEFAULT_CONFORMAL_ALPHA)
}

/// Computes a split-conformal open-set prediction at miscoverage level `alpha`.
pub fn conformal_predict_alpha(text: &str, alpha: f64) -> ConformalPrediction {
    let eff_alpha = if alpha.is_finite() {
        alpha.clamp(0.005, 0.995)
    } else {
        DEFAULT_CONFORMAL_ALPHA
    };

    if detect_romanization(text).is_some() {
        return ConformalPrediction {
            prediction_set: Vec::new(),
            alpha: eff_alpha,
            nonconformity_gap: 0.0,
            open_set_energy: 3.0,
            is_ood: true,
        };
    }

    let lm = model();
    let feat = lm.score_text(text);
    if feat.is_ood || feat.latin_chars < MIN_LATIN_CHARS {
        return ConformalPrediction {
            prediction_set: Vec::new(),
            alpha: eff_alpha,
            nonconformity_gap: 0.0,
            open_set_energy: feat.open_set_energy,
            is_ood: true,
        };
    }

    let probs = softmax_probs(&feat.logits);
    let mut pairs: Vec<(usize, f64)> = probs.iter().copied().enumerate().collect();
    pairs.sort_by(|a, b| b.1.total_cmp(&a.1));

    let p1 = pairs[0].1;
    let p2 = pairs.get(1).map_or(0.0, |x| x.1);
    let nonconformity_gap = (p1 - p2).max(0.0);

    let q = calibrated_quantile(eff_alpha);
    let mut prediction_set = Vec::new();
    let mut cum_before = 0.0f64;
    let is_flat_tie = p1 < 0.35;
    for &(idx, p) in &pairs {
        let score = 1.0 - p;
        if score <= q + 1e-12
            || prediction_set.is_empty()
            || (is_flat_tie && eff_alpha <= 0.25 && cum_before < 0.65 && p >= 0.5 * p1)
        {
            prediction_set.push(PROFILES[idx].code.to_string());
            cum_before += p;
        } else {
            break;
        }
    }

    ConformalPrediction {
        prediction_set,
        alpha: eff_alpha,
        nonconformity_gap,
        open_set_energy: feat.open_set_energy,
        is_ood: false,
    }
}

/// Viterbi / HMM sub-sentence code-switch segmenter over Latin-script token windows.
///
/// Recovers intra-sentence language switches without requiring `.!?` sentence boundaries
/// while suppressing false splits on monolingual sentences and isolated proper nouns.
pub fn segment_code_switches(text: &str) -> Vec<CodeSwitchSpan> {
    let end = text.char_indices().nth(4096).map_or(text.len(), |(i, _)| i);
    let bounded = &text[..end];
    let tokens = extract_alpha_tokens(bounded);
    if tokens.is_empty() {
        return Vec::new();
    }

    let lm = model();
    let n_tok = tokens.len();

    // Compute token-level emission log-scores across all 28 language states.
    let mut raw_emit: Vec<[f64; N_LANGS]> = Vec::with_capacity(n_tok);
    for tok in &tokens {
        raw_emit.push(token_emission_vector(lm, tok));
    }

    if n_tok == 1 {
        let (best_idx, conf) = best_state_with_conf(&raw_emit[0]);
        return vec![CodeSwitchSpan {
            start: tokens[0].start,
            end: tokens[0].end,
            lang: PROFILES[best_idx].code.to_string(),
            confidence: conf,
            token_count: 1,
        }];
    }

    // Add gentle contextual smoothing (without crossing sentence punctuation)
    // so short ambiguous function words ("for", "in", "en") align with local phrases.
    let mut emit = vec![[0.0f64; N_LANGS]; n_tok];
    for t in 0..n_tok {
        for l in 0..N_LANGS {
            let mut val = raw_emit[t][l];
            if t > 0 && !has_sentence_break(bounded, tokens[t - 1].end, tokens[t].start) {
                val += 0.16 * raw_emit[t - 1][l];
            }
            if t + 1 < n_tok && !has_sentence_break(bounded, tokens[t].end, tokens[t + 1].start) {
                val += 0.16 * raw_emit[t + 1][l];
            }
            emit[t][l] = val;
        }
    }

    // Check global dominant language baseline so isolated proper nouns don't falsely switch.
    let mut global_sum = [0.0f64; N_LANGS];
    for row in &raw_emit {
        for l in 0..N_LANGS {
            global_sum[l] += row[l];
        }
    }
    let dominant_idx = global_sum
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(0, |(i, _)| i);

    // Run Viterbi dynamic programming with state-change transition penalty.
    let mut dp = vec![[f64::NEG_INFINITY; N_LANGS]; n_tok];
    let mut back = vec![[0usize; N_LANGS]; n_tok];

    for l in 0..N_LANGS {
        dp[0][l] = emit[0][l];
    }

    for t in 1..n_tok {
        let base_penalty = if has_sentence_break(bounded, tokens[t - 1].end, tokens[t].start) {
            2.4
        } else if tokens[t].capital_initial && tokens[t].mid_sentence {
            // Capitalized mid-sentence proper nouns pay a higher switch barrier unless
            // they carry strong non-host orthographic/morphological evidence.
            4.8
        } else {
            3.6
        };

        for cur in 0..N_LANGS {
            let mut best_prev = 0usize;
            let mut best_val = f64::NEG_INFINITY;
            for (prev, &prev_dp) in dp[t - 1].iter().enumerate() {
                let trans = if prev == cur { 0.0 } else { base_penalty };
                let cand = prev_dp - trans;
                if cand > best_val {
                    best_val = cand;
                    best_prev = prev;
                }
            }
            dp[t][cur] = best_val + emit[t][cur];
            back[t][cur] = best_prev;
        }
    }

    let mut path = vec![0usize; n_tok];
    path[n_tok - 1] = dp[n_tok - 1]
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.total_cmp(b.1))
        .map_or(dominant_idx, |(i, _)| i);
    for t in (1..n_tok).rev() {
        path[t - 1] = back[t][path[t]];
    }

    // Absorb single-token switches whose host emission isn't clearly negative/weaker
    // (protects monolingual sentences with ordinary proper nouns or neutral cognates).
    let raw_spans = merge_path_to_spans(&tokens, &raw_emit, &path);
    if raw_spans.len() <= 1 {
        return raw_spans;
    }

    // Filter out weak non-dominant flicker between close languages when the span
    // remains completely compatible with the dominant language and lacks decisive
    // cross-language divergence (while preserving real intra-sentence code switches
    // like "meeting" / "München" in Spanish or "ready for deployment" in German).
    let mut cleaned = false;
    let mut i = 0usize;
    while i < tokens.len() {
        let s = path[i];
        let mut j = i + 1;
        while j < tokens.len() && path[j] == s {
            j += 1;
        }
        if s != dominant_idx {
            let span_len = j - i;
            let switch_gain: f64 = (i..j)
                .map(|t| raw_emit[t][s] - raw_emit[t][dominant_idx])
                .sum();
            let has_outside_in_dom = (i..j).any(|t| {
                tokens[t].lower.chars().any(|c| {
                    c.is_alphabetic()
                        && !c.is_ascii()
                        && !lm.allowed_non_ascii[dominant_idx].contains(&c)
                })
            });
            let has_outside_in_target = (i..j).any(|t| {
                tokens[t].lower.chars().any(|c| {
                    c.is_alphabetic() && !c.is_ascii() && !lm.allowed_non_ascii[s].contains(&c)
                })
            });
            let min_gain = if has_outside_in_target && !has_outside_in_dom {
                f64::INFINITY
            } else if span_len == 1 && !has_outside_in_dom {
                if tokens[i].capital_initial && tokens[i].mid_sentence {
                    8.5
                } else {
                    4.2
                }
            } else if !has_outside_in_dom {
                2.2 * span_len as f64
            } else {
                1.2 * span_len as f64
            };
            if switch_gain < min_gain {
                for p in &mut path[i..j] {
                    *p = dominant_idx;
                }
                cleaned = true;
            }
        }
        i = j;
    }

    if cleaned {
        merge_path_to_spans(&tokens, &raw_emit, &path)
    } else {
        raw_spans
    }
}

fn has_sentence_break(text: &str, start: usize, end: usize) -> bool {
    text.get(start..end)
        .is_some_and(|gap| gap.contains(['.', '!', '?', '\n', ';']))
}

fn token_emission_vector(lm: &LanguageModel, tok: &AlphaToken) -> [f64; N_LANGS] {
    let mut scores = [0.0f64; N_LANGS];
    let word = tok.lower.as_str();

    for part in token_subparts(word) {
        if let Some(w_vec) = lm.word_weights.get(part) {
            for i in 0..N_LANGS {
                if w_vec[i] > 0.0 {
                    scores[i] += 1.25 * w_vec[i];
                }
            }
            if part == word {
                break;
            }
        }
    }

    let clean_word: String = word.chars().filter(|c| c.is_alphabetic()).collect();
    if !clean_word.is_empty() {
        let mut seen = HashSet::new();
        push_padded_ngrams(&clean_word, |_n, gram| {
            if !seen.insert(gram.to_owned()) {
                return;
            }
            if let Some(g_vec) = lm.ngram_llr.get(gram) {
                for i in 0..N_LANGS {
                    scores[i] += 0.90 * g_vec[i];
                }
            }
        });
    }

    for (i, score) in scores.iter_mut().enumerate() {
        let has_outside = word
            .chars()
            .any(|c| c.is_alphabetic() && !c.is_ascii() && !lm.allowed_non_ascii[i].contains(&c));
        if has_outside {
            *score -= 3.2;
        }
    }
    scores
}

/// Checks whether a sub-sentence span has positive lexical/n-gram grounding in a
/// known profile (used to distinguish genuine code switches from OOD fragments).
pub(crate) fn span_has_lexical_support(sample: &str) -> bool {
    let lm = model();
    let feat = lm.score_text(sample);
    if !feat.is_ood {
        return true;
    }
    let max_logit = feat
        .logits
        .iter()
        .copied()
        .fold(f64::NEG_INFINITY, f64::max);
    let tokens = extract_alpha_tokens(sample);
    let mut hits = [0usize; N_LANGS];
    for tok in &tokens {
        for part in token_subparts(&tok.lower) {
            if let Some(w_vec) = lm.word_weights.get(part) {
                for (i, &v) in w_vec.iter().enumerate() {
                    if v > 0.0 {
                        hits[i] += 1;
                    }
                }
            }
        }
    }
    let max_hits = hits.iter().copied().max().unwrap_or(0);
    max_logit >= 1.5 && max_hits >= 1
}

fn best_state_with_conf(scores: &[f64; N_LANGS]) -> (usize, f64) {
    let probs = softmax_probs(scores);
    let mut best_idx = 0usize;
    let mut best_p = 0.0f64;
    for (i, &p) in probs.iter().enumerate() {
        if p > best_p {
            best_p = p;
            best_idx = i;
        }
    }
    (best_idx, best_p.clamp(0.0, 1.0))
}

fn merge_path_to_spans(
    tokens: &[AlphaToken],
    raw_emit: &[[f64; N_LANGS]],
    path: &[usize],
) -> Vec<CodeSwitchSpan> {
    let mut spans: Vec<CodeSwitchSpan> = Vec::new();
    let mut i = 0usize;
    while i < tokens.len() {
        let lang_idx = path[i];
        let mut j = i + 1;
        while j < tokens.len() && path[j] == lang_idx {
            j += 1;
        }
        let mut sum_emit = [0.0f64; N_LANGS];
        for row in &raw_emit[i..j] {
            for l in 0..N_LANGS {
                sum_emit[l] += row[l];
            }
        }
        let probs = softmax_probs(&sum_emit);
        spans.push(CodeSwitchSpan {
            start: tokens[i].start,
            end: tokens[j - 1].end,
            lang: PROFILES[lang_idx].code.to_string(),
            confidence: probs[lang_idx].clamp(0.0, 1.0),
            token_count: j - i,
        });
        i = j;
    }
    spans
}

/// Detects non-Latin languages written in Latin transliteration (`Arabizi`, `Pinyin`,
/// `Hinglish`, or `Romaji`) so callers can withhold or flag them instead of
/// mislabeling them as European languages.
pub fn detect_romanization(text: &str) -> Option<&'static str> {
    let end = text.char_indices().nth(4096).map_or(text.len(), |(i, _)| i);
    let sample = &text[..end];

    if is_arabizi(sample) {
        return Some("Arabizi");
    }
    if is_pinyin(sample) {
        return Some("Pinyin");
    }
    if is_hinglish(sample) {
        return Some("Hinglish");
    }
    if is_romaji(sample) {
        return Some("Romaji");
    }
    None
}

fn is_arabizi(text: &str) -> bool {
    let mut strong_tokens = 0usize;
    let mut soft_tokens = 0usize;

    for raw in text.split(|c: char| !c.is_alphanumeric()) {
        if raw.len() < 3 || !raw.is_ascii() {
            continue;
        }
        // Reject Base64/camelCase/hex identifiers.
        let mut chars = raw.chars();
        let first_upper = chars.next().is_some_and(|c| c.is_ascii_uppercase());
        let has_mid_upper = raw.chars().skip(1).any(|c| c.is_ascii_uppercase());
        let has_lower = raw.chars().any(|c| c.is_ascii_lowercase());
        if has_mid_upper && has_lower {
            continue;
        }
        let lower = raw.to_ascii_lowercase();
        if lower.starts_with("0x") {
            continue;
        }
        if matches!(
            lower.as_str(),
            "h2o"
                | "co2"
                | "mp3"
                | "utf8"
                | "k8s"
                | "i18n"
                | "l10n"
                | "b2b"
                | "c2c"
                | "p2p"
                | "m2m"
                | "w3c"
                | "sha256"
                | "base64"
                | "win32"
                | "x86"
                | "7zip"
                | "24h"
                | "2nd"
                | "3rd"
                | "5th"
                | "7th"
                | "8th"
                | "9th"
        ) {
            continue;
        }

        let bytes = lower.as_bytes();
        let has_vowel = bytes
            .iter()
            .any(|b| matches!(b, b'a' | b'e' | b'i' | b'o' | b'u'));
        if !has_vowel && !first_upper {
            continue;
        }

        let is_arabizi_digit = |b: u8| matches!(b, b'2' | b'3' | b'5' | b'7' | b'8' | b'9');
        let has_other_digit = bytes
            .iter()
            .any(|&b| b.is_ascii_digit() && !is_arabizi_digit(b));
        if has_other_digit {
            continue;
        }

        let digit_positions: Vec<usize> = bytes
            .iter()
            .enumerate()
            .filter_map(|(i, &b)| is_arabizi_digit(b).then_some(i))
            .collect();
        if digit_positions.is_empty() {
            continue;
        }

        let has_internal = digit_positions
            .iter()
            .any(|&pos| pos > 0 && pos + 1 < bytes.len());
        let has_leading = digit_positions.contains(&0)
            && bytes.get(1).is_some_and(|b| b.is_ascii_alphabetic())
            && bytes.len() >= 4
            && has_vowel
            && !matches!(
                &lower[1..],
                "nd" | "rd" | "th" | "er" | "am" | "pm" | "gb" | "mb" | "kb" | "px" | "kg" | "km"
            );
        let has_trailing = digit_positions
            .last()
            .is_some_and(|&pos| pos == bytes.len() - 1)
            && bytes.len() >= 3
            && has_vowel
            && !lower.ends_with("mp3")
            && !lower.ends_with("v2")
            && !lower.ends_with("v3");

        if has_internal || has_leading {
            strong_tokens += 1;
        } else if has_trailing {
            soft_tokens += 1;
        }
    }

    strong_tokens >= 1 || soft_tokens >= 2
}

fn is_pinyin_exclusive_tone(c: char) -> bool {
    matches!(c, 'ǎ' | 'ǐ' | 'ǒ' | 'ǔ' | 'ō' | 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ')
}

fn strip_pinyin_tone(c: char) -> (char, bool) {
    match c {
        'ā' | 'á' | 'ǎ' | 'à' => ('a', true),
        'ē' | 'é' | 'ě' | 'è' => ('e', true),
        'ī' | 'í' | 'ǐ' | 'ì' => ('i', true),
        'ō' | 'ó' | 'ǒ' | 'ò' => ('o', true),
        'ū' | 'ú' | 'ǔ' | 'ù' => ('u', true),
        'ǖ' | 'ǘ' | 'ǚ' | 'ǜ' | 'ü' => ('v', matches!(c, 'ǖ' | 'ǘ' | 'ǚ' | 'ǜ')),
        _ => (c, false),
    }
}

fn is_pinyin_syllable(s: &str) -> bool {
    const INITIALS: &[&str] = &[
        "zh", "ch", "sh", "b", "p", "m", "f", "d", "t", "n", "l", "g", "k", "h", "j", "q", "x",
        "r", "z", "c", "s", "y", "w", "",
    ];
    const FINALS: &[&str] = &[
        "iang", "iong", "uang", "ueng", "ian", "iao", "uan", "uai", "ang", "eng", "ing", "ong",
        "ia", "ie", "iu", "ua", "uo", "ui", "ue", "ve", "vn", "an", "en", "in", "un", "ai", "ei",
        "ao", "ou", "er", "a", "o", "e", "i", "u", "v",
    ];
    for init in INITIALS {
        if let Some(rest) = s.strip_prefix(init) {
            if FINALS.contains(&rest) {
                return true;
            }
        }
    }
    false
}

fn can_segment_pinyin(ascii_word: &str) -> bool {
    let bytes = ascii_word.as_bytes();
    let n = bytes.len();
    if n == 0 || !bytes.iter().all(|b| b.is_ascii_lowercase()) {
        return false;
    }
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for i in 0..n {
        if !dp[i] {
            continue;
        }
        for len in 1..=6.min(n - i) {
            if is_pinyin_syllable(&ascii_word[i..i + len]) {
                dp[i + len] = true;
            }
        }
    }
    dp[n]
}

fn is_pinyin(text: &str) -> bool {
    let words: Vec<&str> = text
        .unicode_words()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .collect();
    if words.is_empty() {
        return false;
    }

    let mut tone_count = 0usize;
    let mut exclusive_tone_count = 0usize;
    let mut valid_pinyin_words = 0usize;
    let mut non_pinyin_non_ascii = false;

    for raw in &words {
        let lower = raw.to_lowercase();
        let chars: Vec<char> = lower.chars().collect();
        let mut ascii_buf = String::with_capacity(lower.len());
        let mut word_tones = 0usize;
        let mut i = 0usize;
        while i < chars.len() {
            let c = chars[i];
            if !c.is_alphabetic() {
                i += 1;
                continue;
            }
            if is_pinyin_exclusive_tone(c) {
                exclusive_tone_count += 1;
            }
            let (mut base, mut toned) = strip_pinyin_tone(c);
            // Consume NFD combining marks (macron, acute, caron, grave, diaeresis) on vowels.
            let mut j = i + 1;
            while j < chars.len()
                && matches!(
                    chars[j],
                    '\u{0304}' | '\u{0301}' | '\u{030C}' | '\u{0300}' | '\u{0308}'
                )
            {
                let comb = chars[j];
                if comb == '\u{0308}' && base == 'u' {
                    base = 'v';
                } else if matches!(comb, '\u{0304}' | '\u{0301}' | '\u{030C}' | '\u{0300}')
                    && matches!(base, 'a' | 'e' | 'i' | 'o' | 'u' | 'v')
                {
                    toned = true;
                    if (comb == '\u{030C}' && matches!(base, 'a' | 'i' | 'o' | 'u' | 'v'))
                        || (comb == '\u{0304}' && matches!(base, 'o' | 'v'))
                    {
                        exclusive_tone_count += 1;
                    }
                }
                j += 1;
            }
            if toned {
                word_tones += 1;
                tone_count += 1;
            } else if !base.is_ascii() {
                non_pinyin_non_ascii = true;
            }
            ascii_buf.push(base);
            i = j;
        }
        if can_segment_pinyin(&ascii_buf) {
            valid_pinyin_words += 1;
        } else if word_tones > 0 {
            return false;
        }
    }

    if tone_count == 0 || non_pinyin_non_ascii {
        return false;
    }
    let ratio = valid_pinyin_words as f64 / words.len() as f64;
    (exclusive_tone_count >= 1 && ratio >= 0.75) || (tone_count >= 2 && ratio >= 0.85)
}

fn is_hinglish(text: &str) -> bool {
    const STRONG_HI: &[&str] = &[
        "hai", "hain", "hoon", "kya", "kyu", "kyun", "kyunki", "kaise", "kaisa", "kaisi", "kahan",
        "kab", "kaun", "bahut", "bohot", "accha", "achha", "achhi", "aaj", "abhi", "phir", "yeh",
        "woh", "yahan", "wahan", "hum", "tum", "aap", "mera", "meri", "mere", "tera", "teri",
        "apna", "apni", "apne", "hamara", "tumhara", "mujhe", "tujhe", "humein", "mein", "lekin",
        "magar", "toh", "bhi", "nahi", "nahin", "karo", "karna", "karta", "karti", "karte", "kiya",
        "raha", "rahi", "rahe", "gaya", "gayi", "gaye", "chalo", "chalte", "jaana", "aana",
        "khana", "peena", "peene", "ghar", "kaam", "dost", "bhai", "yaar", "duniya", "samay",
        "subah", "shaam", "raat", "baat", "zyada", "bilkul", "zaroor", "shukriya", "kripya",
        "namaste", "theek", "thik", "haal", "mausam", "chai", "wala", "wali", "wale", "kal", "aur",
        "padhi", "kitaab", "jayenge", "khayenge", "chalenge", "poora", "karein",
    ];
    const SOFT_HI: &[&str] = &[
        "ki", "ko", "ka", "ke", "se", "pe", "par", "main", "na", "ho", "hu", "tha", "thi", "log",
        "sab", "koi", "kuch", "mat", "kar", "tumne",
    ];

    let tokens = extract_alpha_tokens(text);
    if tokens.len() < 2 {
        return false;
    }

    let mut strong = 0usize;
    let mut soft = 0usize;
    let mut non_ascii_euro = 0usize;
    for tok in &tokens {
        let w = tok.lower.as_str();
        if w.chars().any(|c| c.is_alphabetic() && !c.is_ascii()) {
            non_ascii_euro += 1;
        }
        if STRONG_HI.contains(&w) {
            strong += 1;
        } else if SOFT_HI.contains(&w) {
            soft += 1;
        }
    }

    if non_ascii_euro > 0 {
        return false;
    }
    strong >= 3 || (strong >= 2 && (strong + soft) * 2 >= tokens.len())
}

fn is_hepburn_word(word: &str) -> bool {
    // Normalize Hepburn macrons (ā ī ū ē ō -> aa ii uu ee oo).
    let mut ascii = String::with_capacity(word.len() + 2);
    for c in word.chars() {
        match c {
            'ā' => ascii.push_str("aa"),
            'ī' => ascii.push_str("ii"),
            'ū' => ascii.push_str("uu"),
            'ē' => ascii.push_str("ee"),
            'ō' => ascii.push_str("oo"),
            c if c.is_ascii_lowercase() => ascii.push(c),
            '\'' => {}
            _ => return false,
        }
    }
    if ascii.is_empty() {
        return false;
    }
    const MORA_ONSETS: &[&str] = &[
        "kya", "kyu", "kyo", "sha", "shu", "sho", "cha", "chu", "cho", "nya", "nyu", "nyo", "hya",
        "hyu", "hyo", "mya", "myu", "myo", "rya", "ryu", "ryo", "gya", "gyu", "gyo", "bya", "byu",
        "byo", "pya", "pyu", "pyo", "shi", "chi", "tsu", "ka", "ki", "ku", "ke", "ko", "sa", "su",
        "se", "so", "ta", "te", "to", "na", "ni", "nu", "ne", "no", "ha", "hi", "fu", "he", "ho",
        "ma", "mi", "mu", "me", "mo", "ya", "yu", "yo", "ra", "ri", "ru", "re", "ro", "wa", "wo",
        "ga", "gi", "gu", "ge", "go", "za", "ji", "zu", "ze", "zo", "da", "de", "do", "ba", "bi",
        "bu", "be", "bo", "pa", "pi", "pu", "pe", "po", "ja", "ju", "jo", "a", "i", "u", "e", "o",
    ];
    let bytes = ascii.as_bytes();
    let n = bytes.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for i in 0..n {
        if !dp[i] {
            continue;
        }
        let rest = &ascii[i..];
        for mora in MORA_ONSETS {
            if rest.starts_with(mora) {
                dp[i + mora.len()] = true;
            }
        }
        // Geminate consonant (kk, ss, tt, pp, cch -> tt/tc/ss/kk/pp).
        if i + 2 <= n && bytes[i] == bytes[i + 1] && matches!(bytes[i], b'k' | b's' | b't' | b'p') {
            for mora in MORA_ONSETS {
                if ascii[i + 1..].starts_with(mora) {
                    dp[i + 1 + mora.len()] = true;
                }
            }
        }
        // Syllabic 'n' (including 'n' before non-vowel or word end).
        if bytes[i] == b'n'
            && (i + 1 == n || !matches!(bytes[i + 1], b'a' | b'e' | b'i' | b'o' | b'u' | b'y'))
        {
            dp[i + 1] = true;
        }
    }
    dp[n]
}

fn is_romaji(text: &str) -> bool {
    const ROMAJI_MARKERS: &[&str] = &[
        "wa",
        "wo",
        "desu",
        "masu",
        "shimasu",
        "shimashita",
        "deshita",
        "shita",
        "mashita",
        "shite",
        "imasu",
        "ikimasu",
        "arimasu",
        "arigatou",
        "gozaimasu",
        "konnichiwa",
        "konbanwa",
        "ohayou",
        "sayonara",
        "sumimasen",
        "watashi",
        "anata",
        "kanojo",
        "kore",
        "sore",
        "kono",
        "sono",
        "doko",
        "nani",
        "hontou",
        "nihon",
        "nihongo",
        "kyou",
        "ashita",
        "kinou",
        "genki",
        "tenki",
        "eki",
        "tomodachi",
        "eiga",
        "benkyou",
        "kudasai",
        "onegaishimasu",
        "daijoubu",
        "wakarimashita",
        "taberu",
        "tabemashita",
        "nomu",
        "miru",
        "iku",
        "kuru",
        "suru",
        "hai",
        "iie",
        "totemo",
        "sukoshi",
        "kawaii",
        "sugoi",
        "sensei",
        "gakusei",
        "sakura",
        "itadakimasu",
    ];
    const ROMAJI_PARTICLES: &[&str] = &[
        "ga", "ni", "no", "de", "to", "mo", "ka", "ne", "yo", "kara", "made",
    ];

    let tokens = extract_alpha_tokens(text);
    if tokens.is_empty() {
        return false;
    }

    let mut hepburn_valid = 0usize;
    let mut strong_hits = 0usize;
    let mut particle_hits = 0usize;
    let mut total_letters = 0usize;
    let mut open_syllable_letters = 0usize;

    for tok in &tokens {
        let w = tok.lower.as_str();
        total_letters += w.chars().filter(|c| c.is_alphabetic()).count();
        if is_hepburn_word(w) {
            hepburn_valid += 1;
            open_syllable_letters += w.chars().filter(|c| c.is_alphabetic()).count();
        }
        if ROMAJI_MARKERS.contains(&w) {
            strong_hits += 1;
        } else if ROMAJI_PARTICLES.contains(&w) {
            particle_hits += 1;
        }
    }

    if total_letters < 6 {
        return false;
    }
    let hepburn_tok_ratio = hepburn_valid as f64 / tokens.len() as f64;
    let open_ratio = open_syllable_letters as f64 / total_letters.max(1) as f64;

    if tokens.len() == 1 {
        return strong_hits == 1 && total_letters >= 7 && hepburn_valid == 1;
    }

    hepburn_tok_ratio >= 0.85
        && open_ratio >= 0.85
        && (strong_hits >= 2 || (strong_hits >= 1 && particle_hits >= 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_conformal_sets_cover_clear_and_ambiguous_nordic_clauses() {
        let es = conformal_predict(
            "El gobierno anunció hoy que el proyecto sobre vivienda tendrá más recursos después de la votación.",
        );
        assert!(!es.is_ood);
        assert_eq!(es.prediction_set, vec!["es".to_string()]);
        assert!(es.nonconformity_gap > 0.35, "{es:?}");

        // Clear singletons for Iberian (es/pt/ca) and Nordic (da/no/sv),
        // plus out-of-offer guards (gl/af/is) returning singleton for explicit refusal.
        for (sample, expected) in [
            (
                "El ayuntamiento aprobó ayer el presupuesto para mejorar el transporte público en toda la ciudad.",
                "es",
            ),
            (
                "O ministério anunciou hoje novas medidas para apoiar as pequenas empresas em todo o país.",
                "pt",
            ),
            (
                "El departament va presentar ahir una proposta per ampliar les biblioteques públiques del barri.",
                "ca",
            ),
            (
                "A deputación anunciou hoxe unha nova axuda para as escolas rurais porque tamén mellora o ensino.",
                "gl",
            ),
            (
                "Folketinget har i dag vedtaget et nyt forslag efter en lang debat i København om arbejdet.",
                "da",
            ),
            (
                "Stortinget vedtok i dag et nytt forslag etter en lang debatt i Oslo om arbeid og samfunn.",
                "no",
            ),
            (
                "Riksdagen beslutade i dag om nya resurser för skolor och sjukvård i hela Sverige.",
                "sv",
            ),
            (
                "Alþingi samþykkti í dag nýtt frumvarp sem á að bæta þjónustu við íbúa um allt land.",
                "is",
            ),
        ] {
            let pred = conformal_predict(sample);
            assert!(!pred.is_ood, "unexpected OOD on {expected}: {pred:?}");
            assert_eq!(
                pred.prediction_set,
                vec![expected.to_string()],
                "for {sample}: {pred:?}"
            );
        }

        // Shared Danish/Norwegian clauses must yield calibrated 2-element prediction sets.
        for shared_clause in [
            "Det er ikke en god dag for os i dag.",
            "Hun har ikke tid til det her i dag.",
        ] {
            let shared = conformal_predict(shared_clause);
            assert!(!shared.is_ood, "{shared:?}");
            assert_eq!(
                shared.prediction_set.len(),
                2,
                "{shared_clause}: {shared:?}"
            );
            assert!(
                shared.prediction_set.contains(&"da".to_string()),
                "{shared:?}"
            );
            assert!(
                shared.prediction_set.contains(&"no".to_string()),
                "{shared:?}"
            );
            assert!(shared.nonconformity_gap < 0.35, "{shared:?}");
        }
    }

    #[test]
    fn empirical_conformal_coverage_meets_target_on_held_out_sentences() {
        let held_out: &[(&str, &str)] = &[
            (
                "en",
                "Every team member should review the security checklist before Friday.",
            ),
            (
                "en",
                "Local files remain on your workstation throughout the entire workflow.",
            ),
            (
                "de",
                "Alle Mitarbeiter müssen den neuen Sicherheitsbericht bis Freitag prüfen.",
            ),
            (
                "de",
                "Die lokalen Dateien bleiben während der gesamten Arbeit auf dem Gerät.",
            ),
            (
                "fr",
                "Chaque membre de l'équipe doit vérifier les consignes de sécurité avant vendredi.",
            ),
            (
                "fr",
                "Les documents restent enregistrés localement sur votre ordinateur sans transfert.",
            ),
            (
                "es",
                "Cada miembro del equipo debe revisar las normas de seguridad antes del viernes.",
            ),
            (
                "es",
                "Los archivos locales permanecen en su equipo durante todo el proceso.",
            ),
            (
                "it",
                "Ogni membro del team deve controllare le regole di sicurezza entro venerdì.",
            ),
            (
                "it",
                "I documenti locali restano sul dispositivo durante tutto il lavoro.",
            ),
            (
                "pt",
                "Cada membro da equipa deve rever as regras de segurança até sexta-feira.",
            ),
            (
                "pt",
                "Os ficheiros locais permanecem no dispositivo durante todo o trabalho.",
            ),
            (
                "nl",
                "Elk teamlid moet de nieuwe veiligheidslijst voor vrijdag zorgvuldig controleren.",
            ),
            (
                "nl",
                "De lokale bestanden blijven tijdens het hele proces op het eigen apparaat.",
            ),
            (
                "pl",
                "Każdy członek zespołu musi sprawdzić listę bezpieczeństwa przed piątkiem.",
            ),
            (
                "pl",
                "Lokalne pliki pozostają na urządzeniu podczas całego procesu pracy.",
            ),
            (
                "fi",
                "Jokaisen tiimin jäsenen täytyy tarkistaa turvallisuuslista ennen perjantaita.",
            ),
            (
                "fi",
                "Paikalliset tiedostot pysyvät laitteella koko työprosessin ajan.",
            ),
            (
                "tr",
                "Her ekip üyesi cuma gününden önce güvenlik listesini dikkatle incelemelidir.",
            ),
            (
                "tr",
                "Yerel dosyalar tüm çalışma süreci boyunca kendi cihazınızda kalır.",
            ),
            (
                "sv",
                "Varje medlem i teamet måste kontrollera säkerhetslistan före fredag.",
            ),
            (
                "sv",
                "De lokala filerna stannar kvar på enheten under hela arbetet.",
            ),
            (
                "cs",
                "Každý člen týmu musí před pátkem zkontrolovat bezpečnostní seznam.",
            ),
            (
                "cs",
                "Místní soubory zůstávají po celou dobu práce pouze na vašem zařízení.",
            ),
            (
                "id",
                "Setiap anggota tim harus memeriksa daftar keamanan sebelum hari Jumat.",
            ),
            (
                "id",
                "Berkas lokal tetap berada di perangkat Anda selama seluruh proses kerja.",
            ),
            (
                "ca",
                "Cada membre de l'equip ha de revisar la llista de seguretat abans de divendres.",
            ),
            (
                "ca",
                "Els fitxers locals romanen al dispositiu durant tot el procés de treball.",
            ),
            (
                "ro",
                "Fiecare membru al echipei trebuie să verifice lista de securitate până vineri.",
            ),
            (
                "ro",
                "Fișierele locale rămân pe dispozitiv pe tot parcursul procesului.",
            ),
            (
                "vi",
                "Mỗi thành viên trong nhóm phải kiểm tra danh sách bảo mật trước thứ Sáu.",
            ),
            (
                "vi",
                "Các tệp cục bộ luôn ở trên thiết bị trong suốt quá trình làm việc.",
            ),
            (
                "da",
                "Hvert medlem af holdet skal kontrollere sikkerhedslisten inden fredag i København.",
            ),
            (
                "da",
                "De lokale filer bliver på enheden gennem hele arbejdet uden overførsel.",
            ),
            (
                "no",
                "Hvert medlem av teamet må kontrollere sikkerhetslisten før fredag i Oslo.",
            ),
            (
                "no",
                "De lokale filene blir værende på enheten gjennom hele arbeidet.",
            ),
            (
                "hr",
                "Svaki član tima mora provjeriti sigurnosni popis prije petka.",
            ),
            (
                "hr",
                "Lokalne datoteke ostaju na uređaju tijekom cijelog radnog procesa.",
            ),
            (
                "sl",
                "Vsak član ekipe mora pred petkom preveriti varnostni seznam.",
            ),
            (
                "sl",
                "Lokalne datoteke ostanejo v napravi med celotnim delovnim postopkom.",
            ),
            (
                "sk",
                "Každý člen tímu musí pred piatkom skontrolovať bezpečnostný zoznam.",
            ),
            (
                "sk",
                "Miestne súbory zostávajú v zariadení počas celého pracovného procesu.",
            ),
            (
                "hu",
                "A csapat minden tagjának péntek előtt ellenőriznie kell a biztonsági listát.",
            ),
            (
                "hu",
                "A helyi fájlok a teljes munkafolyamat során az eszközön maradnak.",
            ),
            (
                "et",
                "Iga meeskonnaliige peab turvalisuse nimekirja enne reedet üle kontrollima.",
            ),
            (
                "et",
                "Kohalikud failid jäävad kogu tööprotsessi ajaks teie seadmesse.",
            ),
            (
                "lv",
                "Katram komandas loceklim līdz piektdienai jāpārbauda drošības saraksts.",
            ),
            (
                "lv",
                "Vietējie faili visa darba procesa laikā paliek jūsu ierīcē.",
            ),
            (
                "lt",
                "Kiekvienas komandos narys iki penktadienio turi patikrinti saugumo sąrašą.",
            ),
            (
                "lt",
                "Vietiniai failai visą darbo procesą lieka tik jūsų įrenginyje.",
            ),
            (
                "af",
                "Elke spanlid moet die veiligheidslys voor Vrydag noukeurig nagaan.",
            ),
            (
                "af",
                "Die plaaslike lêers bly gedurende die hele proses op u toestel.",
            ),
            (
                "is",
                "Hver liðsmaður verður að skoða öryggislistann fyrir föstudaginn.",
            ),
            (
                "is",
                "Staðbundnar skrár verða áfram á tækinu í gegnum allt ferlið.",
            ),
            (
                "gl",
                "Cada membro do equipo debe revisar a lista de seguridade antes do venres.",
            ),
            (
                "gl",
                "Os ficheiros locais permanecen no dispositivo durante todo o traballo.",
            ),
        ];

        let mut covered = 0usize;
        for &(true_lang, sentence) in held_out {
            let pred = conformal_predict(sentence);
            assert!(
                !pred.is_ood,
                "false OOD on {true_lang}: {sentence} ({pred:?})"
            );
            if pred.prediction_set.iter().any(|c| c == true_lang) {
                covered += 1;
            }
        }
        let coverage = covered as f64 / held_out.len() as f64;
        assert!(
            coverage >= 0.90,
            "empirical conformal coverage {coverage:.3} fell below 1 - alpha (0.90)"
        );
    }

    #[test]
    fn conformal_sets_are_nested_in_alpha_and_reject_ood() {
        let text = "Det er ikke en god dag for os i dag.";
        let tight = conformal_predict_alpha(text, 0.35);
        let medium = conformal_predict_alpha(text, 0.10);
        let wide = conformal_predict_alpha(text, 0.02);
        assert!(tight.prediction_set.len() <= medium.prediction_set.len());
        assert!(medium.prediction_set.len() <= wide.prediction_set.len());
        for label in &tight.prediction_set {
            assert!(medium.prediction_set.contains(label));
        }
        for label in &medium.prediction_set {
            assert!(wide.prediction_set.contains(label));
        }

        // Gibberish, Base64, repetition spam, and unseen Latin languages (Welsh/Basque/Esperanto)
        // must cleanly abstain with prediction_set = [] and is_ood = true.
        for ood in [
            "xkqz wjtp mnbv rtyf ghjk pqzm",
            "bvxq zplm ktrw qjfn",
            "SGVsbG8=",
            "0xdeadbeef 0xcafebabe",
            &"the ".repeat(60),
            &"Ääni ".repeat(50),
            "Mae'r rhaglen hon yn helpu pobl i ddysgu Cymraeg bob dydd",
            "Kaixo mundua gaur egun oso polita da eta euskara ikasten ari gara",
            "Mi ŝatas lerni novajn lingvojn ĉar ĝi estas tre interesa",
            "Gallia est omnis divisa in partes tres quarum unam incolunt Belgae",
        ] {
            let pred = conformal_predict(ood);
            assert!(pred.is_ood, "expected OOD for {ood:?}, got {pred:?}");
            assert!(
                pred.prediction_set.is_empty(),
                "expected empty set for {ood:?}, got {pred:?}"
            );
        }
    }

    #[test]
    fn viterbi_recovers_subsentence_switches_without_splitting_monolingual() {
        let mono_es = "El gobierno explicó hoy que el proyecto sobre vivienda tendrá más apoyo después de la reunión.";
        let s_mono = segment_code_switches(mono_es);
        assert_eq!(s_mono.len(), 1, "{s_mono:?}");
        assert_eq!(s_mono[0].lang, "es");

        let mono_ca = "Aquest és el llibre que la Maria va comprar.";
        let s_ca = segment_code_switches(mono_ca);
        assert_eq!(s_ca.len(), 1, "{s_ca:?}");
        assert_eq!(s_ca[0].lang, "ca");

        let cs_de_en = "Das Projekt ist ready for deployment";
        let s_de_en = segment_code_switches(cs_de_en);
        assert_eq!(s_de_en.len(), 2, "{s_de_en:?}");
        assert_eq!(s_de_en[0].lang, "de");
        assert_eq!(
            &cs_de_en[s_de_en[0].start..s_de_en[0].end],
            "Das Projekt ist"
        );
        assert_eq!(s_de_en[1].lang, "en");
        assert_eq!(
            &cs_de_en[s_de_en[1].start..s_de_en[1].end],
            "ready for deployment"
        );

        let cs_tri = "Vamos al meeting en München mañana";
        let s_tri = segment_code_switches(cs_tri);
        let langs: Vec<&str> = s_tri.iter().map(|s| s.lang.as_str()).collect();
        assert!(langs.contains(&"es"), "{s_tri:?}");
        assert!(langs.contains(&"en"), "{s_tri:?}");
        assert!(langs.contains(&"de"), "{s_tri:?}");

        let cs_fr_en = "C'est un bon projet but we need more time today";
        let s_fr_en = segment_code_switches(cs_fr_en);
        assert!(s_fr_en.len() >= 2, "{s_fr_en:?}");
        assert_eq!(s_fr_en[0].lang, "fr");
        assert_eq!(s_fr_en.last().expect("last").lang, "en");
    }

    #[test]
    fn romanization_detector_flags_transliteration_and_spares_european_and_codes() {
        assert_eq!(
            detect_romanization("mar7aba ya 7abibi keef 7alak"),
            Some("Arabizi")
        );
        assert_eq!(
            detect_romanization("ana ba7ib 3arabi ya3ni 5alas"),
            Some("Arabizi")
        );
        assert_eq!(
            detect_romanization("nǐ hǎo, zhōngguó běijīng"),
            Some("Pinyin")
        );
        assert_eq!(
            detect_romanization("ni\u{030C} ha\u{030C}o"),
            Some("Pinyin")
        );
        assert_eq!(detect_romanization("wǒmen xuéxí pǔtōnghuà"), Some("Pinyin"));
        assert_eq!(
            detect_romanization("Watashi wa nihongo wo benkyou shite imasu."),
            Some("Romaji")
        );
        assert_eq!(
            detect_romanization("Kyou wa ii tenki desu ne."),
            Some("Romaji")
        );
        assert_eq!(
            detect_romanization("Aaj mausam bahut accha hai, chalo ghar chalte hain."),
            Some("Hinglish")
        );
        assert_eq!(
            detect_romanization("Mujhe kal office jaana hai aur kaam bahut zyada hai."),
            Some("Hinglish")
        );

        // Must NEVER false-positive on Czech ě, Latvian ā/ē/ī/ū, Lithuanian ū,
        // European languages, Indonesian, Vietnamese, Base64, or technical codes.
        for clean in [
            "Toto je první vlak, který jede do Prahy. Děti sedí u okna.",
            "Valdība šodien apstiprināja likumprojektu un mēs esam gatavi rīt.",
            "Vyriausybė patvirtino projektą, kuris pagerins būsimą prieinamumą.",
            "Kami berangkat dari stasiun ini pada pukul enam pagi.",
            "Đây là một câu bằng tiếng Việt.",
            "Review the main budget locally in v2 using utf8 and sha256 on the 3rd floor.",
            "SGVsbG8= h2o co2 k8s i18n 3rd 7th 24h",
            "El presidente habló sobre la casa de mi madre.",
        ] {
            assert_eq!(
                detect_romanization(clean),
                None,
                "false positive romanization on {clean:?}"
            );
        }

        // Degenerate / empty / non-Latin boundary inputs must never panic.
        for empty_or_short in ["", "   ", "12345", "OK", "日本語の文書"] {
            let pred = conformal_predict(empty_or_short);
            assert!(pred.is_ood);
            assert!(pred.prediction_set.is_empty());
            assert_eq!(detect_romanization(empty_or_short), None);
            let spans = segment_code_switches(empty_or_short);
            for sp in &spans {
                assert!(empty_or_short.is_char_boundary(sp.start));
                assert!(empty_or_short.is_char_boundary(sp.end));
                assert!(sp.start < sp.end);
            }
        }
    }
}
