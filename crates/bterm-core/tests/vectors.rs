//! Replays vectors produced by the Python reference encoder that ships with
//! the font generator (`fontgen/bterm_fontgen/vectors.py`). If these fail
//! after regenerating the font, regenerate the vectors too.

use bterm_core::{decode, encode, ClusterMap, WidthModel};

#[test]
fn rust_and_python_encoders_agree() {
    let data = include_str!("vectors.tsv");
    let header = data.lines().next().unwrap();
    let id = ClusterMap::embedded().id();
    assert!(header.contains(id), "vectors.tsv was generated for another map (crate has {id}): {header}");

    let mut checked = 0;
    for line in data.lines().skip(1) {
        let mut cols = line.split('\t');
        let (model, text, expected) = (cols.next().unwrap(), cols.next().unwrap(), cols.next().unwrap());
        let model = WidthModel::from_name(model).unwrap();
        let expected: String = expected
            .split(' ')
            .filter(|s| !s.is_empty())
            .map(|h| char::from_u32(u32::from_str_radix(h, 16).unwrap()).unwrap())
            .collect();
        let got = encode(text, &model);
        assert_eq!(got, expected, "{model:?} {text:?}");
        // A ZWJ that only requests a half form is not kept (the font draws the
        // conjunct either way); everything else must come back exactly.
        let want = bterm_core::cluster::normalize(text).replace('\u{200D}', "");
        assert_eq!(decode(&got).replace('\u{200D}', ""), want, "decode {model:?} {text:?}");
        checked += 1;
    }
    assert!(checked > 3000, "only {checked} vectors");
}
