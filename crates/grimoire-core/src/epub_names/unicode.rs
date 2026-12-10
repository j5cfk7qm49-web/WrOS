//! Unicode 16.0.0 punctuation and full default case folding.
//! Data from Python 3.14's Unicode Character Database (category P*, and
//! scalar casefold mappings that differ from lowercase).

pub(super) fn is_punctuation(ch: char) -> bool {
    matches!(ch,
          '\u{21}'..='\u{23}'
        | '\u{25}'..='\u{2a}'
        | '\u{2c}'..='\u{2f}'
        | '\u{3a}'..='\u{3b}'
        | '\u{3f}'..='\u{40}'
        | '\u{5b}'..='\u{5d}'
        | '\u{5f}'
        | '\u{7b}'
        | '\u{7d}'
        | '\u{a1}'
        | '\u{a7}'
        | '\u{ab}'
        | '\u{b6}'..='\u{b7}'
        | '\u{bb}'
        | '\u{bf}'
        | '\u{37e}'
        | '\u{387}'
        | '\u{55a}'..='\u{55f}'
        | '\u{589}'..='\u{58a}'
        | '\u{5be}'
        | '\u{5c0}'
        | '\u{5c3}'
        | '\u{5c6}'
        | '\u{5f3}'..='\u{5f4}'
        | '\u{609}'..='\u{60a}'
        | '\u{60c}'..='\u{60d}'
        | '\u{61b}'
        | '\u{61d}'..='\u{61f}'
        | '\u{66a}'..='\u{66d}'
        | '\u{6d4}'
        | '\u{700}'..='\u{70d}'
        | '\u{7f7}'..='\u{7f9}'
        | '\u{830}'..='\u{83e}'
        | '\u{85e}'
        | '\u{964}'..='\u{965}'
        | '\u{970}'
        | '\u{9fd}'
        | '\u{a76}'
        | '\u{af0}'
        | '\u{c77}'
        | '\u{c84}'
        | '\u{df4}'
        | '\u{e4f}'
        | '\u{e5a}'..='\u{e5b}'
        | '\u{f04}'..='\u{f12}'
        | '\u{f14}'
        | '\u{f3a}'..='\u{f3d}'
        | '\u{f85}'
        | '\u{fd0}'..='\u{fd4}'
        | '\u{fd9}'..='\u{fda}'
        | '\u{104a}'..='\u{104f}'
        | '\u{10fb}'
        | '\u{1360}'..='\u{1368}'
        | '\u{1400}'
        | '\u{166e}'
        | '\u{169b}'..='\u{169c}'
        | '\u{16eb}'..='\u{16ed}'
        | '\u{1735}'..='\u{1736}'
        | '\u{17d4}'..='\u{17d6}'
        | '\u{17d8}'..='\u{17da}'
        | '\u{1800}'..='\u{180a}'
        | '\u{1944}'..='\u{1945}'
        | '\u{1a1e}'..='\u{1a1f}'
        | '\u{1aa0}'..='\u{1aa6}'
        | '\u{1aa8}'..='\u{1aad}'
        | '\u{1b4e}'..='\u{1b4f}'
        | '\u{1b5a}'..='\u{1b60}'
        | '\u{1b7d}'..='\u{1b7f}'
        | '\u{1bfc}'..='\u{1bff}'
        | '\u{1c3b}'..='\u{1c3f}'
        | '\u{1c7e}'..='\u{1c7f}'
        | '\u{1cc0}'..='\u{1cc7}'
        | '\u{1cd3}'
        | '\u{2010}'..='\u{2027}'
        | '\u{2030}'..='\u{2043}'
        | '\u{2045}'..='\u{2051}'
        | '\u{2053}'..='\u{205e}'
        | '\u{207d}'..='\u{207e}'
        | '\u{208d}'..='\u{208e}'
        | '\u{2308}'..='\u{230b}'
        | '\u{2329}'..='\u{232a}'
        | '\u{2768}'..='\u{2775}'
        | '\u{27c5}'..='\u{27c6}'
        | '\u{27e6}'..='\u{27ef}'
        | '\u{2983}'..='\u{2998}'
        | '\u{29d8}'..='\u{29db}'
        | '\u{29fc}'..='\u{29fd}'
        | '\u{2cf9}'..='\u{2cfc}'
        | '\u{2cfe}'..='\u{2cff}'
        | '\u{2d70}'
        | '\u{2e00}'..='\u{2e2e}'
        | '\u{2e30}'..='\u{2e4f}'
        | '\u{2e52}'..='\u{2e5d}'
        | '\u{3001}'..='\u{3003}'
        | '\u{3008}'..='\u{3011}'
        | '\u{3014}'..='\u{301f}'
        | '\u{3030}'
        | '\u{303d}'
        | '\u{30a0}'
        | '\u{30fb}'
        | '\u{a4fe}'..='\u{a4ff}'
        | '\u{a60d}'..='\u{a60f}'
        | '\u{a673}'
        | '\u{a67e}'
        | '\u{a6f2}'..='\u{a6f7}'
        | '\u{a874}'..='\u{a877}'
        | '\u{a8ce}'..='\u{a8cf}'
        | '\u{a8f8}'..='\u{a8fa}'
        | '\u{a8fc}'
        | '\u{a92e}'..='\u{a92f}'
        | '\u{a95f}'
        | '\u{a9c1}'..='\u{a9cd}'
        | '\u{a9de}'..='\u{a9df}'
        | '\u{aa5c}'..='\u{aa5f}'
        | '\u{aade}'..='\u{aadf}'
        | '\u{aaf0}'..='\u{aaf1}'
        | '\u{abeb}'
        | '\u{fd3e}'..='\u{fd3f}'
        | '\u{fe10}'..='\u{fe19}'
        | '\u{fe30}'..='\u{fe52}'
        | '\u{fe54}'..='\u{fe61}'
        | '\u{fe63}'
        | '\u{fe68}'
        | '\u{fe6a}'..='\u{fe6b}'
        | '\u{ff01}'..='\u{ff03}'
        | '\u{ff05}'..='\u{ff0a}'
        | '\u{ff0c}'..='\u{ff0f}'
        | '\u{ff1a}'..='\u{ff1b}'
        | '\u{ff1f}'..='\u{ff20}'
        | '\u{ff3b}'..='\u{ff3d}'
        | '\u{ff3f}'
        | '\u{ff5b}'
        | '\u{ff5d}'
        | '\u{ff5f}'..='\u{ff65}'
        | '\u{10100}'..='\u{10102}'
        | '\u{1039f}'
        | '\u{103d0}'
        | '\u{1056f}'
        | '\u{10857}'
        | '\u{1091f}'
        | '\u{1093f}'
        | '\u{10a50}'..='\u{10a58}'
        | '\u{10a7f}'
        | '\u{10af0}'..='\u{10af6}'
        | '\u{10b39}'..='\u{10b3f}'
        | '\u{10b99}'..='\u{10b9c}'
        | '\u{10d6e}'
        | '\u{10ead}'
        | '\u{10f55}'..='\u{10f59}'
        | '\u{10f86}'..='\u{10f89}'
        | '\u{11047}'..='\u{1104d}'
        | '\u{110bb}'..='\u{110bc}'
        | '\u{110be}'..='\u{110c1}'
        | '\u{11140}'..='\u{11143}'
        | '\u{11174}'..='\u{11175}'
        | '\u{111c5}'..='\u{111c8}'
        | '\u{111cd}'
        | '\u{111db}'
        | '\u{111dd}'..='\u{111df}'
        | '\u{11238}'..='\u{1123d}'
        | '\u{112a9}'
        | '\u{113d4}'..='\u{113d5}'
        | '\u{113d7}'..='\u{113d8}'
        | '\u{1144b}'..='\u{1144f}'
        | '\u{1145a}'..='\u{1145b}'
        | '\u{1145d}'
        | '\u{114c6}'
        | '\u{115c1}'..='\u{115d7}'
        | '\u{11641}'..='\u{11643}'
        | '\u{11660}'..='\u{1166c}'
        | '\u{116b9}'
        | '\u{1173c}'..='\u{1173e}'
        | '\u{1183b}'
        | '\u{11944}'..='\u{11946}'
        | '\u{119e2}'
        | '\u{11a3f}'..='\u{11a46}'
        | '\u{11a9a}'..='\u{11a9c}'
        | '\u{11a9e}'..='\u{11aa2}'
        | '\u{11b00}'..='\u{11b09}'
        | '\u{11be1}'
        | '\u{11c41}'..='\u{11c45}'
        | '\u{11c70}'..='\u{11c71}'
        | '\u{11ef7}'..='\u{11ef8}'
        | '\u{11f43}'..='\u{11f4f}'
        | '\u{11fff}'
        | '\u{12470}'..='\u{12474}'
        | '\u{12ff1}'..='\u{12ff2}'
        | '\u{16a6e}'..='\u{16a6f}'
        | '\u{16af5}'
        | '\u{16b37}'..='\u{16b3b}'
        | '\u{16b44}'
        | '\u{16d6d}'..='\u{16d6f}'
        | '\u{16e97}'..='\u{16e9a}'
        | '\u{16fe2}'
        | '\u{1bc9f}'
        | '\u{1da87}'..='\u{1da8b}'
        | '\u{1e5ff}'
        | '\u{1e95e}'..='\u{1e95f}'
    )
}

pub(crate) fn fold(ch: char, out: &mut String) {
    match ch {
        '\u{13a0}'..='\u{13f5}' | '\u{13f8}'..='\u{13fd}' | '\u{ab70}'..='\u{abbf}' => {
            out.extend(ch.to_uppercase());
        }
        '\u{b5}' => out.push('\u{3bc}'),
        '\u{df}' => out.push_str("\u{73}\u{73}"),
        '\u{149}' => out.push_str("\u{2bc}\u{6e}"),
        '\u{17f}' => out.push('\u{73}'),
        '\u{1f0}' => out.push_str("\u{6a}\u{30c}"),
        '\u{345}' => out.push('\u{3b9}'),
        '\u{390}' => out.push_str("\u{3b9}\u{308}\u{301}"),
        '\u{3b0}' => out.push_str("\u{3c5}\u{308}\u{301}"),
        '\u{3c2}' => out.push('\u{3c3}'),
        '\u{3d0}' => out.push('\u{3b2}'),
        '\u{3d1}' => out.push('\u{3b8}'),
        '\u{3d5}' => out.push('\u{3c6}'),
        '\u{3d6}' => out.push('\u{3c0}'),
        '\u{3f0}' => out.push('\u{3ba}'),
        '\u{3f1}' => out.push('\u{3c1}'),
        '\u{3f5}' => out.push('\u{3b5}'),
        '\u{587}' => out.push_str("\u{565}\u{582}"),
        '\u{1c80}' => out.push('\u{432}'),
        '\u{1c81}' => out.push('\u{434}'),
        '\u{1c82}' => out.push('\u{43e}'),
        '\u{1c83}' => out.push('\u{441}'),
        '\u{1c84}' => out.push('\u{442}'),
        '\u{1c85}' => out.push('\u{442}'),
        '\u{1c86}' => out.push('\u{44a}'),
        '\u{1c87}' => out.push('\u{463}'),
        '\u{1c88}' => out.push('\u{a64b}'),
        '\u{1e96}' => out.push_str("\u{68}\u{331}"),
        '\u{1e97}' => out.push_str("\u{74}\u{308}"),
        '\u{1e98}' => out.push_str("\u{77}\u{30a}"),
        '\u{1e99}' => out.push_str("\u{79}\u{30a}"),
        '\u{1e9a}' => out.push_str("\u{61}\u{2be}"),
        '\u{1e9b}' => out.push('\u{1e61}'),
        '\u{1e9e}' => out.push_str("\u{73}\u{73}"),
        '\u{1f50}' => out.push_str("\u{3c5}\u{313}"),
        '\u{1f52}' => out.push_str("\u{3c5}\u{313}\u{300}"),
        '\u{1f54}' => out.push_str("\u{3c5}\u{313}\u{301}"),
        '\u{1f56}' => out.push_str("\u{3c5}\u{313}\u{342}"),
        '\u{1f80}' => out.push_str("\u{1f00}\u{3b9}"),
        '\u{1f81}' => out.push_str("\u{1f01}\u{3b9}"),
        '\u{1f82}' => out.push_str("\u{1f02}\u{3b9}"),
        '\u{1f83}' => out.push_str("\u{1f03}\u{3b9}"),
        '\u{1f84}' => out.push_str("\u{1f04}\u{3b9}"),
        '\u{1f85}' => out.push_str("\u{1f05}\u{3b9}"),
        '\u{1f86}' => out.push_str("\u{1f06}\u{3b9}"),
        '\u{1f87}' => out.push_str("\u{1f07}\u{3b9}"),
        '\u{1f88}' => out.push_str("\u{1f00}\u{3b9}"),
        '\u{1f89}' => out.push_str("\u{1f01}\u{3b9}"),
        '\u{1f8a}' => out.push_str("\u{1f02}\u{3b9}"),
        '\u{1f8b}' => out.push_str("\u{1f03}\u{3b9}"),
        '\u{1f8c}' => out.push_str("\u{1f04}\u{3b9}"),
        '\u{1f8d}' => out.push_str("\u{1f05}\u{3b9}"),
        '\u{1f8e}' => out.push_str("\u{1f06}\u{3b9}"),
        '\u{1f8f}' => out.push_str("\u{1f07}\u{3b9}"),
        '\u{1f90}' => out.push_str("\u{1f20}\u{3b9}"),
        '\u{1f91}' => out.push_str("\u{1f21}\u{3b9}"),
        '\u{1f92}' => out.push_str("\u{1f22}\u{3b9}"),
        '\u{1f93}' => out.push_str("\u{1f23}\u{3b9}"),
        '\u{1f94}' => out.push_str("\u{1f24}\u{3b9}"),
        '\u{1f95}' => out.push_str("\u{1f25}\u{3b9}"),
        '\u{1f96}' => out.push_str("\u{1f26}\u{3b9}"),
        '\u{1f97}' => out.push_str("\u{1f27}\u{3b9}"),
        '\u{1f98}' => out.push_str("\u{1f20}\u{3b9}"),
        '\u{1f99}' => out.push_str("\u{1f21}\u{3b9}"),
        '\u{1f9a}' => out.push_str("\u{1f22}\u{3b9}"),
        '\u{1f9b}' => out.push_str("\u{1f23}\u{3b9}"),
        '\u{1f9c}' => out.push_str("\u{1f24}\u{3b9}"),
        '\u{1f9d}' => out.push_str("\u{1f25}\u{3b9}"),
        '\u{1f9e}' => out.push_str("\u{1f26}\u{3b9}"),
        '\u{1f9f}' => out.push_str("\u{1f27}\u{3b9}"),
        '\u{1fa0}' => out.push_str("\u{1f60}\u{3b9}"),
        '\u{1fa1}' => out.push_str("\u{1f61}\u{3b9}"),
        '\u{1fa2}' => out.push_str("\u{1f62}\u{3b9}"),
        '\u{1fa3}' => out.push_str("\u{1f63}\u{3b9}"),
        '\u{1fa4}' => out.push_str("\u{1f64}\u{3b9}"),
        '\u{1fa5}' => out.push_str("\u{1f65}\u{3b9}"),
        '\u{1fa6}' => out.push_str("\u{1f66}\u{3b9}"),
        '\u{1fa7}' => out.push_str("\u{1f67}\u{3b9}"),
        '\u{1fa8}' => out.push_str("\u{1f60}\u{3b9}"),
        '\u{1fa9}' => out.push_str("\u{1f61}\u{3b9}"),
        '\u{1faa}' => out.push_str("\u{1f62}\u{3b9}"),
        '\u{1fab}' => out.push_str("\u{1f63}\u{3b9}"),
        '\u{1fac}' => out.push_str("\u{1f64}\u{3b9}"),
        '\u{1fad}' => out.push_str("\u{1f65}\u{3b9}"),
        '\u{1fae}' => out.push_str("\u{1f66}\u{3b9}"),
        '\u{1faf}' => out.push_str("\u{1f67}\u{3b9}"),
        '\u{1fb2}' => out.push_str("\u{1f70}\u{3b9}"),
        '\u{1fb3}' => out.push_str("\u{3b1}\u{3b9}"),
        '\u{1fb4}' => out.push_str("\u{3ac}\u{3b9}"),
        '\u{1fb6}' => out.push_str("\u{3b1}\u{342}"),
        '\u{1fb7}' => out.push_str("\u{3b1}\u{342}\u{3b9}"),
        '\u{1fbc}' => out.push_str("\u{3b1}\u{3b9}"),
        '\u{1fbe}' => out.push('\u{3b9}'),
        '\u{1fc2}' => out.push_str("\u{1f74}\u{3b9}"),
        '\u{1fc3}' => out.push_str("\u{3b7}\u{3b9}"),
        '\u{1fc4}' => out.push_str("\u{3ae}\u{3b9}"),
        '\u{1fc6}' => out.push_str("\u{3b7}\u{342}"),
        '\u{1fc7}' => out.push_str("\u{3b7}\u{342}\u{3b9}"),
        '\u{1fcc}' => out.push_str("\u{3b7}\u{3b9}"),
        '\u{1fd2}' => out.push_str("\u{3b9}\u{308}\u{300}"),
        '\u{1fd3}' => out.push_str("\u{3b9}\u{308}\u{301}"),
        '\u{1fd6}' => out.push_str("\u{3b9}\u{342}"),
        '\u{1fd7}' => out.push_str("\u{3b9}\u{308}\u{342}"),
        '\u{1fe2}' => out.push_str("\u{3c5}\u{308}\u{300}"),
        '\u{1fe3}' => out.push_str("\u{3c5}\u{308}\u{301}"),
        '\u{1fe4}' => out.push_str("\u{3c1}\u{313}"),
        '\u{1fe6}' => out.push_str("\u{3c5}\u{342}"),
        '\u{1fe7}' => out.push_str("\u{3c5}\u{308}\u{342}"),
        '\u{1ff2}' => out.push_str("\u{1f7c}\u{3b9}"),
        '\u{1ff3}' => out.push_str("\u{3c9}\u{3b9}"),
        '\u{1ff4}' => out.push_str("\u{3ce}\u{3b9}"),
        '\u{1ff6}' => out.push_str("\u{3c9}\u{342}"),
        '\u{1ff7}' => out.push_str("\u{3c9}\u{342}\u{3b9}"),
        '\u{1ffc}' => out.push_str("\u{3c9}\u{3b9}"),
        '\u{fb00}' => out.push_str("\u{66}\u{66}"),
        '\u{fb01}' => out.push_str("\u{66}\u{69}"),
        '\u{fb02}' => out.push_str("\u{66}\u{6c}"),
        '\u{fb03}' => out.push_str("\u{66}\u{66}\u{69}"),
        '\u{fb04}' => out.push_str("\u{66}\u{66}\u{6c}"),
        '\u{fb05}' => out.push_str("\u{73}\u{74}"),
        '\u{fb06}' => out.push_str("\u{73}\u{74}"),
        '\u{fb13}' => out.push_str("\u{574}\u{576}"),
        '\u{fb14}' => out.push_str("\u{574}\u{565}"),
        '\u{fb15}' => out.push_str("\u{574}\u{56b}"),
        '\u{fb16}' => out.push_str("\u{57e}\u{576}"),
        '\u{fb17}' => out.push_str("\u{574}\u{56d}"),
        _ => out.extend(ch.to_lowercase()),
    }
}
