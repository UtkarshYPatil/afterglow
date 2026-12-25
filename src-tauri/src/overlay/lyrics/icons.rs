//! Which icon goes with which word.

use std::{collections::HashMap, sync::LazyLock};

/// Names from Phosphor (phosphoricons.com), each with the words that show it. English only.
/// Other forms of a word, such as "stars" or "dancing", are found by `icon_for`.
const ICONS: &[(&str, &str)] = &[
    ("airplane-tilt", "plane airplane flight fly flying flew jet"),
    ("alarm", "alarm wake woke awake"),
    ("alien", "alien"),
    ("anchor", "anchor"),
    (
        "arrow-circle-down",
        "down low lower fall fell fallen drop bottom sink",
    ),
    ("arrow-circle-up", "up rise higher climb"),
    ("baby", "child children kid"),
    ("bank", "bank"),
    ("barbell", "strong stronger strength"),
    ("basketball", "basketball"),
    ("bed", "bed sleep slept asleep tired pillow"),
    ("beer-stein", "beer"),
    ("bell-ringing", "bell ring rang"),
    ("bicycle", "bicycle bike"),
    ("biohazard", "poison toxic"),
    ("bird", "bird free freedom dove"),
    ("boat", "boat ship"),
    ("bomb", "bomb boom explode"),
    ("bone", "bone"),
    ("book-open", "book read story stories page"),
    ("boxing-glove", "fight fighter fought punch"),
    ("brain", "brain mind think thought"),
    ("brandy", "whiskey whisky"),
    ("bridge", "bridge"),
    ("briefcase", "work job"),
    ("bug", "bug"),
    ("buildings", "city cities town downtown"),
    ("bus", "bus"),
    ("butterfly", "butterfly butterflies"),
    ("cactus", "desert"),
    ("cake", "cake birthday"),
    (
        "calendar-blank",
        "today tomorrow yesterday monday tuesday wednesday thursday friday saturday sunday weekend week month year january february april june july august september october november december",
    ),
    ("camera", "camera picture photo photograph"),
    ("campfire", "campfire"),
    ("car", "car drive driver drove ride rode"),
    ("castle-turret", "castle tower"),
    ("cat", "cat kitten"),
    ("champagne", "champagne"),
    (
        "chat-circle-dots",
        "talk speak spoke say saying said text message word conversation",
    ),
    ("check-circle", "yes"),
    ("cherries", "cherry cherries"),
    ("church", "church"),
    ("cigarette", "cigarette smoke"),
    ("clock", "clock hour minute late"),
    ("cloud", "cloud"),
    ("cloud-fog", "fog mist haze"),
    ("cloud-lightning", "storm thunder"),
    ("cloud-moon", "dream dreamt dreamer"),
    ("cloud-rain", "rain"),
    ("cloud-sun", "sky skies weather"),
    ("clover", "clover"),
    ("coffee", "coffee tea"),
    ("coins", "coin penny pennies dime"),
    ("compass", "compass"),
    ("confetti", "party celebrate"),
    ("cookie", "cookie"),
    ("cross", "cross jesus"),
    ("crown", "crown king queen royal"),
    ("diamond", "diamond"),
    ("dice-five", "dice gamble bet"),
    ("disco-ball", "disco club dancefloor"),
    ("dog", "dog puppy wolf wolves"),
    ("door-open", "door"),
    ("dress", "dress"),
    ("drop", "water river tear blood bleed"),
    ("ear", "hear heard listen ear"),
    ("envelope-simple", "letter mail"),
    ("eye", "eye see seeing saw seen look watch stare"),
    ("feather", "feather wing angel"),
    ("film-slate", "movie film scene hollywood"),
    ("fire", "fire burn burnt hot heat"),
    ("fish-simple", "fish"),
    ("flag", "flag"),
    ("flame", "flame candle spark"),
    ("flower", "flower garden bloom petal"),
    ("flower-tulip", "rose tulip"),
    ("footprints", "step footstep follow"),
    ("fork-knife", "eat eating food hungry dinner"),
    ("game-controller", "game"),
    ("ghost", "ghost haunt"),
    ("gift", "gift"),
    ("globe-hemisphere-west", "world earth"),
    ("graduation-cap", "school teacher"),
    ("guitar", "guitar"),
    ("hammer", "hammer build built"),
    ("hand", "hand hold held touch finger"),
    ("hand-fist", "power fist"),
    ("hand-palm", "stop"),
    ("hand-waving", "hello hey goodbye bye wave"),
    ("hands-clapping", "clap applause"),
    (
        "hands-praying",
        "pray prayer god heaven lord amen holy faith believe",
    ),
    ("handshake", "promise deal friend"),
    ("headphones", "headphone"),
    ("heart", "heart love loved lover darling"),
    ("heart-break", "heartbreak heartbroken broken broke"),
    ("heartbeat", "heartbeat alive pulse"),
    ("high-heel", "heel"),
    ("horse", "horse"),
    ("hourglass-medium", "time wait slow slowly forever patience"),
    ("house", "home house"),
    ("ice-cream", "candy sugar"),
    ("island", "island beach paradise"),
    ("key", "key"),
    ("leaf", "leaf autumn"),
    ("lightbulb", "light idea"),
    ("lightning", "lightning electric energy"),
    ("link", "chain"),
    ("lock-key", "lock secret"),
    ("magic-wand", "magic spell"),
    ("magnifying-glass", "find found search"),
    ("map-trifold", "map"),
    ("microphone-stage", "sing sang sung singer microphone"),
    ("money", "money cash rich dollar pay paying paid"),
    ("moon", "moon moonlight midnight"),
    ("moon-stars", "night tonight evening"),
    ("motorcycle", "motorcycle"),
    ("mountains", "mountain hill valley"),
    ("music-notes", "music song melody tune radio"),
    ("newspaper", "paper news"),
    ("peace", "peace"),
    ("pen-nib", "write wrote written pen"),
    ("person-arms-spread", "dance dancer body"),
    ("person-simple-run", "run ran chase escape"),
    ("person-simple-swim", "swim swam"),
    ("person-simple-walk", "walk"),
    ("phone", "phone call telephone"),
    ("piano-keys", "piano"),
    ("pill", "pill medicine drug"),
    ("pizza", "pizza"),
    ("planet", "planet space universe"),
    ("question", "why question"),
    ("rainbow", "rainbow"),
    ("road-horizon", "road street highway"),
    ("robot", "robot"),
    ("rocket-launch", "rocket"),
    ("sailboat", "sail sea ocean shore"),
    ("shield", "shield protect safe"),
    ("shooting-star", "wish"),
    ("signature", "name"),
    ("skull", "dead death die skull"),
    ("smiley", "smile laugh happy lucky glad joy"),
    ("smiley-angry", "angry hate mad"),
    ("smiley-nervous", "afraid scared fear nervous"),
    ("smiley-sad", "sad cry crying cried lonely alone"),
    ("smiley-wink", "baby babe honey"),
    ("smiley-x-eyes", "crazy insane dizzy"),
    ("sneaker", "shoe"),
    ("snowflake", "snow cold winter ice frozen freeze"),
    ("soccer-ball", "football soccer"),
    ("sparkle", "gold golden shine shone glow glitter bright"),
    ("speaker-high", "loud louder noise sound shout scream"),
    ("speaker-slash", "quiet silence silent"),
    ("speedometer", "fast faster speed race"),
    ("star", "star"),
    ("sun", "sun sunshine sunlight summer day"),
    ("sun-horizon", "morning sunrise sunset dawn"),
    ("sunglasses", "cool sunglasses"),
    ("sword", "sword war battle soldier"),
    ("t-shirt", "shirt"),
    ("target", "target aim"),
    ("television", "television tv"),
    ("ticket", "ticket"),
    ("train-simple", "train"),
    ("tree", "tree forest wood"),
    ("trophy", "win won winner trophy champion victory"),
    ("truck", "truck"),
    ("umbrella", "umbrella"),
    ("user", "you your"),
    (
        "users-three",
        "we us everybody everyone people together family",
    ),
    ("vinyl-record", "record vinyl"),
    ("wall", "wall"),
    ("warning", "danger warning trouble"),
    ("wind", "wind breeze blow blew"),
    ("wine", "wine drink drank drunk"),
];

/// Words that only look like a form of one above.
const OTHERS: &[&str] = &["kidding", "latin", "won't"];

static BY_WORD: LazyLock<HashMap<&str, &str>> = LazyLock::new(|| {
    let words = |(icon, words): &(&'static str, &'static str)| {
        let icon = *icon;
        words.split(' ').map(move |word| (word, icon))
    };
    ICONS.iter().flat_map(words).collect()
});

/// The name of the icon for a word as it stands in the lyrics, if it has one.
pub fn icon_for(word: &str) -> Option<&'static str> {
    let word = word.to_lowercase().replace('\u{2019}', "'");
    let word = word.trim_matches(|c: char| !c.is_alphanumeric());
    if OTHERS.contains(&word) {
        return None;
    }
    let find = |word: &str| BY_WORD.get(word).copied();
    if let Some(icon) = find(word) {
        return Some(icon);
    }
    // "you're", "moon's"
    if let Some((stem, _)) = word.split_once('\'')
        && let Some(icon) = find(stem)
    {
        return Some(icon);
    }
    if let Some(icon) = word
        .strip_suffix('s')
        .filter(|s| s.len() > 2)
        .and_then(find)
    {
        return Some(icon);
    }
    ["es", "d", "ed", "ing", "in"]
        .iter()
        .filter_map(|ending| word.strip_suffix(ending))
        .filter(|stem| stem.chars().count() >= 3)
        .find_map(|stem| {
            // "dancing", then "burning", then "running". Short stems are too often another word:
            // "cares" has nothing to do with "car".
            let whole = || find(stem).filter(|_| stem.len() > 3);
            let undoubled = || {
                let shorter = stem.strip_suffix(stem.chars().last()?)?;
                find(shorter).filter(|_| {
                    !shorter.ends_with('e') && stem.ends_with(&shorter[shorter.len() - 1..])
                })
            };
            find(&format!("{stem}e")).or_else(whole).or_else(undoubled)
        })
}

/// Every icon that can come up.
#[cfg(test)]
pub fn all() -> impl Iterator<Item = &'static str> {
    ICONS.iter().map(|(icon, _)| *icon)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_words_in_all_their_forms() {
        for (word, icon) in [
            ("Moon,", "moon"),
            ("(stars)", "star"),
            ("you're", "user"),
            ("you\u{2019}re", "user"),
            ("running", "person-simple-run"),
            ("runnin'", "person-simple-run"),
            ("DANCING", "person-arms-spread"),
            ("burned", "fire"),
            ("wishes", "shooting-star"),
            ("staring", "eye"),
            ("lovin'", "heart"),
            ("called", "phone"),
            ("days", "sun"),
            ("Roses", "flower-tulip"),
        ] {
            assert_eq!(icon_for(word), Some(icon), "{word}");
        }
    }

    #[test]
    fn leaves_other_words_alone() {
        for word in [
            "",
            "...",
            "the",
            "thing",
            "is",
            "bring",
            "用",
            "'s",
            "under",
            "cares",
            "caring",
            "better",
            "again",
            "begin",
            "this",
            "é",
            "need",
            "won't",
            "won\u{2019}t",
            "weed",
            "latin",
            "kidding",
        ] {
            assert_eq!(icon_for(word), None, "{word}");
        }
    }

    #[test]
    fn every_word_has_one_icon() {
        let words: usize = ICONS.iter().map(|(_, w)| w.split(' ').count()).sum();
        assert_eq!(BY_WORD.len(), words, "a word is listed twice");
    }
}
