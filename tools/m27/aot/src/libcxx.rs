//! libc++.dylib exports that return a class in memory, by name: a non-template function's mangled name does not say
//! what it returns. arm64 passes the result address in x8, x86_64 as a hidden first argument (bridge::Kind::SretX8).
//! Paths and path iterators, file_status (it has a destructor of its own), space_info (24 bytes) and strings. Most of
//! them are rt/aot_cxx.cpp's, which converts the dylib's x86-layout results to the arm (alternate) layout.

use crate::macho::{Fixup, Macho};

/// sorted in byte order (binary search)
const SRET: &[&str] = &[
    "__ZNKSt3__110error_code7messageEv",
    "__ZNKSt3__115error_condition7messageEv",
    "__ZNKSt3__14__fs10filesystem4path16lexically_normalEv",
    "__ZNKSt3__14__fs10filesystem4path18lexically_relativeERKS2_",
    "__ZNKSt3__14__fs10filesystem4path3endEv",
    "__ZNKSt3__14__fs10filesystem4path5beginEv",
    "__ZNKSt3__16locale4nameEv",
    "__ZNSt3__14__fs10filesystem10__absoluteERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem11__canonicalERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem14__current_pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem14__read_symlinkERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem16__symlink_statusERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem18__weakly_canonicalERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem21__temp_directory_pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem7__spaceERKNS1_4pathEPNS_10error_codeE",
    "__ZNSt3__14__fs10filesystem8__statusERKNS1_4pathEPNS_10error_codeE",
];

pub fn returns_class(name: &str) -> bool {
    SRET.binary_search(&name).is_ok() || name.starts_with("__ZNSt3__110to_wstringE")
}

/// Encodings of a result that is a string of the other layout as well as in memory (rt/aot_abi.c, asig.str).
const STR: &str = "{astr=QQQ}";
const WSTR: &str = "{awstr=QQQ}";

/// Which locale facet a mangled class name is: its parts and whether its characters are wide.
fn facet(class: &str) -> Option<(&'static str, bool)> {
    const FACETS: &[(&str, &str)] = &[
        ("8numpunct", "numpunct"),
        ("15numpunct_byname", "numpunct"),
        ("10moneypunct", "moneypunct"),
        ("17moneypunct_byname", "moneypunct"),
        ("7collate", "collate"),
        ("14collate_byname", "collate"),
    ];
    FACETS.iter().find_map(|&(m, f)| match class.strip_prefix(m)? {
        "IcE" | "IcLb0EE" | "IcLb1EE" => Some((f, false)),
        "IwE" | "IwLb0EE" | "IwLb1EE" => Some((f, true)),
        _ => None,
    })
}

/// money_put::do_put(iterator, bool, ios_base &, char_type, ...) for a number and for a string of digits: std::put_money.
/// The iterator is one pointer, `e` a long double.
const MONEY_PUT: [(&str, &str); 4] = [
    ("9money_putIcNS_19ostreambuf_iteratorIcNS_11char_traitsIcEEEEE6do_putES4_bRNS_8ios_baseEce", "^v^v^vB^vce"),
    ("9money_putIwNS_19ostreambuf_iteratorIwNS_11char_traitsIwEEEEE6do_putES4_bRNS_8ios_baseEwe", "^v^v^vB^vie"),
    ("9money_putIcNS_19ostreambuf_iteratorIcNS_11char_traitsIcEEEEE6do_putES4_bRNS_8ios_baseEcRKNS_12basic_stringIcS3_NS_9allocatorIcEEEE", "^v^v^vB^vc^{astr=QQQ}"),
    ("9money_putIwNS_19ostreambuf_iteratorIwNS_11char_traitsIwEEEEE6do_putES4_bRNS_8ios_baseEwRKNS_12basic_stringIwS3_NS_9allocatorIwEEEE", "^v^v^vB^vi^{awstr=QQQ}"),
];

/// The signature of a facet's virtual function in libc++.dylib that returns a string. Arm code reaches these through the
/// facet's vtable, so the runtime finds them by name when it is given a pointer (bridge::icsig_entries).
///
/// And money_put's, by which std::put_money reaches the program's std::moneypunct.
pub fn facet_sig(name: &str) -> Option<String> {
    let rest = name.trim_start_matches('_').strip_prefix("ZNKSt3__1")?;
    if let Some(p) = MONEY_PUT.iter().find(|p| p.0 == rest) {
        return Some(p.1.into());
    }
    let at = rest.find("E1")? + 1; // the end of the class's arguments, then the length of the function's name
    let (f, wide) = facet(&rest[..at])?;
    let text = if wide { WSTR } else { STR };
    Some(match (f, &rest[at..]) {
        ("numpunct" | "moneypunct", "11do_groupingEv") => format!("{STR}^v"),
        ("numpunct", "11do_truenameEv" | "12do_falsenameEv") => format!("{text}^v"),
        ("moneypunct", "14do_curr_symbolEv" | "16do_positive_signEv" | "16do_negative_signEv") => format!("{text}^v"),
        ("collate", "12do_transformEPKcS3_" | "12do_transformEPKwS3_") => format!("{text}^v^v^v"),
        _ => return None,
    })
}

/// All of them, as dladdr names them, if the program can get at one: whoever uses a facet imports its id, vtable,
/// typeinfo or a function.
pub fn facet_names(m: &Macho) -> Vec<String> {
    let used = |f: &str| m.imports.iter().any(|i| i.name.contains("St3__1") && i.name.contains(f));
    let mut out = vec![];
    if used("9money_put") {
        out.extend(MONEY_PUT.map(|p| format!("_ZNKSt3__1{}", p.0)));
    }
    for (c, text) in [('c', "PKcS3_"), ('w', "PKwS3_")] {
        if used("numpunct") {
            out.extend(["11do_grouping", "11do_truename", "12do_falsename"].map(|n| format!("_ZNKSt3__18numpunctI{c}E{n}Ev")));
        }
        for class in ["10moneypunct", "17moneypunct_byname"].iter().filter(|_| used("moneypunct")) {
            for (n, intl) in ["11do_grouping", "14do_curr_symbol", "16do_positive_sign", "16do_negative_sign"].iter().flat_map(|n| [(n, 0), (n, 1)]) {
                out.push(format!("_ZNKSt3__1{class}I{c}Lb{intl}EE{n}Ev"));
            }
        }
        if used("7collate") || used("14collate") {
            out.extend(["7collate", "14collate_byname"].map(|k| format!("_ZNKSt3__1{k}I{c}E12do_transformE{text}")));
        }
    }
    out
}

/// The other way round: the program's own classes derived from std::numpunct and std::moneypunct, whose functions native
/// libc++ calls (every number or amount printed or read asks for the grouping). It passes the result's address first and
/// takes its own string layout, the arm function wants x8 and builds the other one: SIGBUS (KNOWN-ISSUES A20). So these
/// functions get typed entries. A program has no names for them; the classes' typeinfo tells: it points to its base's,
/// down to the import of libc++'s, and the word after it in a vtable is the first function.
pub fn facet_entries(m: &Macho, is_entry: impl Fn(u64) -> bool) -> Vec<(u64, String)> {
    let mut infos: Vec<(u64, &'static str, bool)> = vec![]; // typeinfo of the program, its facet
    // __si_class_type_info: vtable, name, base. __vmi_class_type_info: vtable, name, flags and count, then (base, offset)
    // pairs; only a facet at offset 0 has the vtable looked for here.
    let of = |base: u64| -> Option<u64> {
        [16, 24].into_iter().find_map(|d| {
            let t = base.checked_sub(d)?;
            let Some(Fixup::Bind { import, .. }) = m.fixups.get(&t) else { return None };
            let vmi = match m.imports[*import].name.as_str() {
                "__ZTVN10__cxxabiv120__si_class_type_infoE" => false,
                "__ZTVN10__cxxabiv121__vmi_class_type_infoE" => true,
                _ => return None,
            };
            (vmi == (d == 24) && (!vmi || m.r64(base + 8)? >> 8 == 0)).then_some(t)
        })
    };
    for (&a, f) in &m.fixups {
        let Fixup::Bind { import, addend: 0 } = f else { continue };
        let Some((f, wide)) = m.imports[*import].name.strip_prefix("__ZTINSt3__1").and_then(|n| facet(n.strip_suffix('E')?)) else { continue };
        if let Some(t) = of(a).filter(|_| f != "collate") {
            infos.push((t, f, wide));
        }
    }
    if infos.is_empty() {
        return vec![];
    }
    let mut to: std::collections::HashMap<u64, Vec<u64>> = std::collections::HashMap::new();
    for (&a, f) in &m.fixups {
        if let Fixup::Rebase { target, .. } = f {
            to.entry(*target).or_default().push(a);
        }
    }
    let mut out = std::collections::BTreeMap::new();
    let mut i = 0;
    while i < infos.len() {
        let (t, f, wide) = infos[i];
        i += 1;
        for &a in to.get(&t).into_iter().flatten() {
            if let Some(d) = of(a) {
                if infos.iter().all(|e| e.0 != d) {
                    infos.push((d, f, wide)); // a class derived from this one
                }
                continue;
            }
            // a vtable: the destructors, __on_zero_shared, do_decimal_point, do_thousands_sep, then the strings
            if a.checked_sub(8).and_then(|z| m.r64(z)) != Some(0) || m.fixups.contains_key(&(a - 8)) {
                continue;
            }
            let texts = if f == "numpunct" { 2 } else { 3 };
            for k in 0..=texts {
                if let Some(Fixup::Rebase { target, .. }) = m.fixups.get(&(a + 8 * (6 + k))) {
                    if is_entry(*target) {
                        out.insert(*target, format!("{}^v", if wide && k > 0 { WSTR } else { STR }));
                    }
                }
            }
        }
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorted() {
        assert!(SRET.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn names() {
        assert!(returns_class("__ZNSt3__14__fs10filesystem11__canonicalERKNS1_4pathEPNS_10error_codeE"));
        assert!(returns_class("__ZNSt3__14__fs10filesystem8__statusERKNS1_4pathEPNS_10error_codeE"));
        assert!(returns_class("__ZNKSt3__14__fs10filesystem4path5beginEv"));
        assert!(returns_class("__ZNSt3__110to_wstringEi"));
        // a bool, a uintmax_t, a reference
        assert!(!returns_class("__ZNSt3__14__fs10filesystem20__create_directoriesERKNS1_4pathEPNS_10error_codeE"));
        assert!(!returns_class("__ZNSt3__14__fs10filesystem11__file_sizeERKNS1_4pathEPNS_10error_codeE"));
        assert!(!returns_class("__ZNKSt3__14__fs10filesystem18directory_iterator13__dereferenceEv"));
    }

    #[test]
    fn facet_functions() {
        let mut m = crate::cfg::tests::image(&[0xd65f_03c0]);
        assert!(facet_names(&m).is_empty());
        for n in ["__ZNSt3__18numpunctIcE2idE", "__ZTINSt3__110moneypunctIcLb0EEE", "__ZNSt3__17collateIcE2idE", "__ZNSt3__19money_putIcE2idE"] {
            m.imports.push(crate::macho::Import { name: n.into(), lib_ordinal: 1, weak: false });
        }
        let all = facet_names(&m);
        assert_eq!(all.len(), 4 + 6 + 32 + 4);
        assert!(all.iter().all(|n| facet_sig(n).is_some()));
        assert_eq!(facet_sig("__ZNKSt3__18numpunctIwE11do_truenameEv").unwrap(), "{awstr=QQQ}^v");
        assert_eq!(facet_sig("__ZNKSt3__18numpunctIwE11do_groupingEv").unwrap(), "{astr=QQQ}^v"); // char always
        for n in ["__ZNKSt3__18numpunctIcE16do_decimal_pointEv", "__ZNKSt3__17collateIcE10do_compareEPKcS3_S3_S3_", "__ZNKSt3__16locale4nameEv"] {
            assert_eq!(facet_sig(n), None, "{n}");
        }
    }

    /// typeinfo of a class of the program, of one derived from it, and their vtables
    #[test]
    fn own_facets() {
        let mut m = crate::cfg::tests::image(&[0xd65f_03c0]);
        let first = m.imports.len();
        for n in ["__ZTVN10__cxxabiv120__si_class_type_infoE", "__ZTINSt3__18numpunctIwEE", "__ZTINSt3__17collateIcEE"] {
            m.imports.push(crate::macho::Import { name: n.into(), lib_ordinal: 1, weak: false });
        }
        let d = m.segs.iter().find(|s| m.off_of(s.vmaddr).is_some_and(|o| m.data[o + 0x2000..o + 0x3000].iter().all(|&b| b == 0))).unwrap().vmaddr + 0x2000;
        let reb = |t| Fixup::Rebase { target: t, high8: 0 };
        let bind = |i, addend| Fixup::Bind { import: first + i, addend };
        // info at d, derived info at d+0x40, vtables at d+0x100 (its typeinfo word at +8) and d+0x200
        m.fixups.extend([(d, bind(0, 16)), (d + 16, bind(1, 0)), (d + 0x40, bind(0, 16)), (d + 0x50, reb(d))]);
        m.fixups.extend([(d + 0x108, reb(d)), (d + 0x138, reb(0x70)), (d + 0x140, reb(0x71)), (d + 0x130, reb(0x72))]);
        m.fixups.extend([(d + 0x208, reb(d + 0x40)), (d + 0x238, reb(0x70)), (d + 0x248, reb(0x73))]);
        // a facet native code never calls for a string
        m.fixups.extend([(d + 0x80, bind(0, 16)), (d + 0x90, bind(2, 0)), (d + 0x308, reb(d + 0x80)), (d + 0x338, reb(0x74))]);
        let e = |a, s: &str| (a, format!("{s}^v"));
        assert_eq!(facet_entries(&m, |_| true), [e(0x70, STR), e(0x71, WSTR), e(0x73, WSTR)]);
        assert!(crate::objc::needs_typed(&facet_entries(&m, |a| a == 0x70)[0].1));
    }

    #[test]
    fn bridged_as_sret() {
        use crate::bridge::{classify, Kind};
        for n in SRET {
            assert!(matches!(classify(n), Kind::SretX8), "{n}");
        }
        // a path constructor is still a constructor (it returns `this` on arm64)
        assert!(matches!(
            classify("__ZNSt3__14__fs10filesystem18directory_iteratorC1ERKNS1_4pathEPNS_10error_codeENS1_17directory_optionsE"),
            Kind::ReturnsThis
        ));
    }
}
