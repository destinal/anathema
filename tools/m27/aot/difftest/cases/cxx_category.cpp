// difftest: flags="-O2 -std=c++20"
// Error categories of the program's own: message() returns a std::string, and libc++ calls it. llvm-nm died on every file
// that is no object file: the result's address arrived as `this`, the category as the number. And ==, which asks
// the categories: two different errors compared equal when the library left junk above its bool.
#include <cstdio>
#include <string>
#include <system_error>

struct Short : std::error_category {
    const char *name() const noexcept override { return "short"; }
    std::string message(int ev) const override {
        static const char *const t[] = {"one", "two", "three"};
        return ev >= 1 && ev <= 3 ? t[ev - 1] : "none";
    }
};
struct Long : std::error_category {
    const char *name() const noexcept override { return "long"; }
    std::string message(int ev) const override {
        return std::string(name()) + " text that does not fit into the string itself, number " + std::to_string(ev);
    }
    std::error_condition default_error_condition(int ev) const noexcept override {
        return ev == 7 ? std::make_error_condition(std::errc::no_such_file_or_directory) : std::error_condition(ev, *this);
    }
    bool equivalent(int ev, const std::error_condition &c) const noexcept override { return default_error_condition(ev) == c; }
};

int main() {
    static Short s;
    static Long l;
    volatile int two = 2, seven = 7, minus = -5;
    std::error_code a(two, s), b(seven, l), c(minus, l), d(two, std::generic_category()), e(two, std::system_category());
    for (auto &x : {a, b, c, d, e}) printf("%s %d: %s\n", x.category().name(), x.value(), x.message().c_str());
    printf("condition: %s | %s\n", a.default_error_condition().message().c_str(), b.default_error_condition().message().c_str());
    printf("direct: %s | %s\n", a.category().message(1).c_str(), d.category().message(1).c_str());
    // equivalent() is the library's for the first, ours for the others; its bool as a number shows the whole register
    for (auto &x : {a, b, c, d, e})
        for (auto y : {std::errc::no_such_file_or_directory, std::errc::permission_denied})
            printf("%s %d is %d: %s %d\n", x.category().name(), x.value(), (int)y, x == y ? "yes" : "no", x == y);
    try {
        throw std::system_error(b, "opening");
    } catch (const std::system_error &x) {
        printf("%s | %s\n", x.what(), x.code().message().c_str());
    }
    for (int i = 0; i < 1000; i++)
        if (std::error_code(i, l).message().size() < 50) return 1;
}
