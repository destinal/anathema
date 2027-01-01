// difftest: flags="-O2 -std=c++20"
// Locale facets whose functions return a std::string, in both directions. Native libc++ calls the program's own ones for
// every number or amount it prints or reads: SIGBUS, as the result's address arrived as `this`. And the program calls
// libc++'s through their vtable: the string came back in the x86_64 layout ("true" with its length byte in front).
#include <cstdio>
#include <iomanip>
#include <locale>
#include <sstream>
#include <string>

struct Group : std::numpunct<char> {
    char do_thousands_sep() const override { return '\''; }
    std::string do_grouping() const override { return "\3\2"; }
};
struct Names : Group { // derived from a class of the program
    std::string do_truename() const override { return "yes, and in more letters than fit into the string itself"; }
    std::string do_falsename() const override { return "twenty-two characters."; } // the longest that fits
};
struct Tag {
    virtual ~Tag() {}
    int tag = 5;
};
struct Both : std::numpunct<char>, Tag { // two bases: another kind of typeinfo
    std::string do_truename() const override { return tag == 5 ? "both" : "lost"; }
};
struct Wide : std::numpunct<wchar_t> {
    std::string do_grouping() const override { return "\1"; }
    std::wstring do_truename() const override { return L"wahr"; } // four fit
    std::wstring do_falsename() const override { return L"falsch"; }
};
template <class C, bool I> struct Money : std::moneypunct<C, I> {
    using S = std::basic_string<C>;
    using P = std::money_base::pattern;
    C do_decimal_point() const override { return ','; }
    C do_thousands_sep() const override { return '.'; }
    std::string do_grouping() const override { return "\3"; }
    S do_curr_symbol() const override { return I ? S(30, 'E') : S(3, 'e'); }
    S do_positive_sign() const override { return S(1, '+'); }
    S do_negative_sign() const override { return S(2, '-'); }
    int do_frac_digits() const override { return 2; }
    P do_pos_format() const override { return {{std::money_base::sign, std::money_base::value, std::money_base::space, std::money_base::symbol}}; }
    P do_neg_format() const override { return do_pos_format(); }
};

template <class T> std::ostringstream out(T *facet) {
    std::ostringstream o;
    o.imbue(std::locale(std::locale::classic(), facet));
    return o;
}
static void show(const char *what, const std::string &s) { printf("%s: %zu [%s]\n", what, s.size(), s.c_str()); }
static void show(const char *what, const std::wstring &s) {
    printf("%s: %zu [", what, s.size());
    for (wchar_t c : s) printf("%c", (int)c);
    printf("]\n");
}

int main() {
    volatile long n = 1234567890;
    volatile bool yes = true, no = false;
    auto a = out(new Group);
    a << n << ' ' << -n << ' ' << std::fixed << 98765.5;
    show("own grouping", a.str());
    std::istringstream in("12'34'567 8");
    in.imbue(a.getloc());
    long back = 0;
    in >> back;
    printf("read: %ld\n", back);

    auto b = out(new Names);
    b << std::boolalpha << yes << '|' << no << '|' << n;
    show("derived, names", b.str());
    auto c = out(new Both);
    c << std::boolalpha << yes << no;
    show("two bases", c.str());

    std::wostringstream w;
    w.imbue(std::locale(std::locale::classic(), new Wide));
    w << std::boolalpha << yes << L' ' << no << L' ' << 1234;
    show("wide", w.str());

    auto m = out(new Money<char, false>);
    m << std::showbase << std::put_money(1234567.0L) << '|' << std::put_money("-99");
    show("money", m.str());
    auto i = out(new Money<char, true>);
    i << std::showbase << std::put_money(1234567.0L, true);
    show("money, international", i.str());
    std::wostringstream wm;
    wm.imbue(std::locale(std::locale::classic(), new Money<wchar_t, false>));
    wm << std::showbase << std::put_money(-1234567.0L);
    show("money, wide", wm.str());

    // the program calls: its own facet, then the library's
    auto &own = std::use_facet<std::numpunct<char>>(b.getloc());
    show("called here", own.truename() + own.falsename());
    std::locale l = std::locale::classic();
    auto &p = std::use_facet<std::numpunct<char>>(l);
    show("library", p.truename() + p.falsename() + p.grouping());
    auto &q = std::use_facet<std::numpunct<wchar_t>>(l);
    show("library, wide", q.truename());
    show("library, wide", q.falsename());
    auto &k = std::use_facet<std::collate<char>>(l);
    std::string s = "a key that is longer than twenty-two characters", t = "short";
    show("key", k.transform(s.data(), s.data() + s.size()));
    show("key", k.transform(t.data(), t.data() + t.size()));
    std::wstring u = L"wide key";
    show("key, wide", std::use_facet<std::collate<wchar_t>>(l).transform(u.data(), u.data() + u.size()));
    show("money sign", std::use_facet<std::moneypunct<char, true>>(l).negative_sign());
}
