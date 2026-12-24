// host test for pchgpio.h: against the GPIO tables of real firmware and against fake registers.
// clang++ -std=gnu++17 -o /tmp/t test.cpp && /tmp/t
#include "pchgpio.h"
#include "firmware_tables.h"
#include <assert.h>
#include <stdio.h>
#include <map>
#include <set>
#include <utility>
#include <vector>

// Every group of the driver's tables is a row of the firmware's, number for number, and what it leaves out is not a
// group a GpioInt can name on a laptop (virtual pads, SPI, JTAG).
static void checkTables() {
    std::set<const pchgpio_device *> seen;
    int ids = 0;
    for (const fw_table &t : fw_tables) {
        for (const char *id : t.ids) {
            if (!id) continue;
            const pchgpio_device *d = pchgpio_lookup(id);
            assert(d);
            assert(t.dumps >= 2);
            seen.insert(d);
            ids++;
            std::set<int> bars;
            for (int i = 0; i < d->ngroups; i++) {
                const pchgpio_group *g = &d->groups[i];
                const int pads = g->limit - g->base + 1;
                int rows = 0;
                for (int k = 0; k < t.ngroups; k++) {
                    const fw_group *f = &t.groups[k];
                    if (f->bar != g->bar || f->padcfg != g->padcfg) continue;
                    // OpenBSD and NetBSD also count the clock pads at a group's end, which have no pin in the firmware
                    assert(pads >= f->pads && pads - f->pads <= 3);
                    // Alder Lake-S: the firmware gives GPP_J the pins of GPP_B, so a GpioInt can't mean GPP_J
                    const bool twice = f->gpiobase == 160 && g->gpiobase == 64 && f->padcfg == 0xa00;
                    assert(f->gpiobase == g->gpiobase || twice);
                    assert(f->pad_own == g->pad_own);
                    assert((int)f->hostsw_own == d->hostsw_own + g->bank * 4);
                    rows++;
                }
                if (rows != 1) printf("%s: group at %d/0x%x has %d rows\n", id, g->bar, g->padcfg, rows);
                assert(rows == 1);
                bars.insert(g->bar);
                assert(pads <= 32 && g->gpiobase + pads <= d->npins && d->npins <= PCHGPIO_MAXPINS);
                // the first pad of a community is at PADBAR
                assert(g->padcfg >= d->padbar && (g->padcfg - d->padbar) % d->pad_size == 0);
            }
            assert((int)bars.size() == pchgpio_nbars(d) && pchgpio_nbars(d) <= PCHGPIO_MAXCOM);
            for (int k = 0; k < t.ngroups; k++) {
                const fw_group *f = &t.groups[k];
                bool have = f->bar < 0 || f->gpiobase < 0;
                for (int i = 0; i < d->ngroups; i++)
                    have |= d->groups[i].bar == f->bar && d->groups[i].padcfg == f->padcfg;
                if (!have) printf("%s (%s): not in the driver: community %d, 0x%x, %d pads, first pin %d\n", id, t.what,
                                  f->bar, f->padcfg, f->pads, f->gpiobase);
            }
        }
    }
    assert(ids == PCHGPIO_NDEVICES);        // no id without firmware to prove its table
    assert(!pchgpio_lookup("INT34C8") &&
           !pchgpio_lookup("INTC1082") && !pchgpio_lookup("AMDI0030") && !pchgpio_lookup(nullptr));
}

// no two pins share a register bit, and every pin of every table finds its way back
static void checkPins() {
    for (int i = 0; i < PCHGPIO_NDEVICES; i++) {
        const pchgpio_device *d = pchgpio_devices[i].device;
        std::set<std::pair<int, uint32_t>> dw0;
        std::set<std::pair<std::pair<int, uint32_t>, uint32_t>> ie, own;
        int n = 0, pads = 0;
        for (int k = 0; k < d->ngroups; k++) pads += d->groups[k].limit - d->groups[k].base + 1;
        for (int pin = 0; pin < d->npins; pin++) {
            pchgpio_pin p;
            if (!pchgpio_find_pin(d, pin, &p)) continue;
            n++;
            assert(dw0.insert({p.bar, p.dw0}).second);
            assert(ie.insert({{p.bar, p.ie}, p.bit}).second);
            assert(own.insert({{p.bar, p.own}, (uint32_t)p.own_shift}).second);
            assert(p.own < p.host && p.host < p.is && p.is < p.ie && p.ie < p.dw0);
        }
        assert(n == pads);
        pchgpio_pin p;
        assert(!pchgpio_find_pin(d, d->npins, &p) && !pchgpio_find_pin(d, -1, &p));
    }
}

static pchgpio_pin at(const char *id, int pin) {
    pchgpio_pin p = {};
    assert(pchgpio_find_pin(pchgpio_lookup(id), pin, &p));
    return p;
}

// by hand from the firmware's tables, one pin each where a mistake is easy
static void checkKnown() {
    pchgpio_pin p = at("INT344B", 23);              // GPP_A23
    assert(p.bar == 0 && p.dw0 == 0x4b8 && p.own == 0x28 && p.own_shift == 28 && p.host == 0xd0 && p.is == 0x100 &&
           p.ie == 0x120 && p.bit == 1u << 23);
    p = at("INT345D", 120);                         // GPP_F0: after the 13 pads of GPP_E, but 24 pins after its first
    assert(p.bar == 1 && p.dw0 == 0x5e8 && p.own == 0x40 && p.host == 0xdc && p.bit == 1);
    p = at("INT3450", 320);                         // GPP_I0: its community starts with pads that aren't pins
    assert(p.bar == 3 && p.dw0 == 0x740 && p.host == 0xc8);
    p = at("INT34C6", 352);                         // GPP_H0: community 4 is the fourth range
    assert(p.bar == 3 && p.dw0 == 0x600);
    p = at("INTC1055", 0x120 + 17);                 // GPP_F17
    assert(p.bar == 2 && p.dw0 == 0x880 + 17 * 16 && p.own == 0x34 && p.own_shift == 4 && p.host == 0xb4 &&
           p.is == 0x104 && p.ie == 0x124 && p.bit == 1u << 17);
    p = at("INTC1057", 0xa0);                       // the same pin number is GPP_H0 on Alder Lake-N, GPP_D0 on -P
    assert(p.bar == 1 && p.dw0 == 0x8c0);
    assert(at("INTC1055", 0xa0).dw0 == 0x900);
    p = at("INTC1085", 256);                        // GPP_A0 behind the SPI pads
    assert(p.bar == 2 && p.dw0 == 0x790 && p.is == 0x204);
    p = at("INTC1083", 32);                         // GPP_V0 behind the processor's five
    assert(p.bar == 0 && p.dw0 == 0x650 && p.own == 0xb4 && p.host == 0x144 && p.ie == 0x214);
    pchgpio_pin none;
    assert(!pchgpio_find_pin(pchgpio_lookup("INT34BB"), 25, &none));        // a hole between GPP_A and GPP_B
}

// registers with the status bits' write-one-to-clear; every write is noted
struct Fake {
    const pchgpio_device *d;
    std::map<std::pair<int, uint32_t>, uint32_t> reg;
    std::vector<std::pair<int, uint32_t>> writes;
    std::vector<int> seen;
};
static uint32_t rd(void *c, int bar, uint32_t r) { return ((Fake *)c)->reg[{bar, r}]; }
static void wr(void *c, int bar, uint32_t r, uint32_t v) {
    Fake *f = (Fake *)c;
    f->writes.push_back({bar, r});
    if (r >= f->d->gpi_is && r < f->d->gpi_ie) f->reg[{bar, r}] &= ~v;
    else f->reg[{bar, r}] = v;
}
static void took(void *c, int pin, const pchgpio_pin *p) {
    Fake *f = (Fake *)c;
    f->seen.push_back(pin);
    pchgpio_regs regs = {rd, wr, f};
    pchgpio_write(&regs, p->bar, p->is, p->bit);
}

static void checkPad(const char *id, int pin) {
    Fake f = {pchgpio_lookup(id), {}, {}, {}};
    pchgpio_regs regs = {rd, wr, &f};
    const pchgpio_pin p = at(id, pin);
    const uint32_t good = 0x44000000 | PCHGPIO_CONF_TXDIS;

    assert(!pchgpio_layout_ok(&regs, f.d));
    for (int b = 0; b < pchgpio_nbars(f.d); b++) f.reg[{b, PCHGPIO_PADBAR}] = f.d->padbar;
    assert(pchgpio_layout_ok(&regs, f.d));
    f.reg[{pchgpio_nbars(f.d) - 1, PCHGPIO_PADBAR}] = 0xffffffff;       // one community isn't there
    assert(!pchgpio_layout_ok(&regs, f.d));

    f.reg[{p.bar, p.dw0}] = good;
    f.reg[{p.bar, p.host}] = p.bit;
    assert(!pchgpio_pad_check(&regs, &p));
    for (uint32_t owner = 1; owner < 4; owner++) {                      // CSME, ISH
        f.reg[{p.bar, p.own}] = owner << p.own_shift;
        assert(pchgpio_pad_check(&regs, &p));
    }
    f.reg[{p.bar, p.own}] = ~(3u << p.own_shift);                       // all pads but this one belong to others
    assert(!pchgpio_pad_check(&regs, &p));
    f.reg[{p.bar, p.host}] = ~p.bit;
    assert(pchgpio_pad_check(&regs, &p));
    f.reg[{p.bar, p.host}] = p.bit;
    f.reg[{p.bar, p.dw0}] = good | 0x400;                               // native function
    assert(pchgpio_pad_check(&regs, &p));
    f.reg[{p.bar, p.dw0}] = good & ~PCHGPIO_CONF_TXDIS;                 // an output
    assert(pchgpio_pad_check(&regs, &p));
    assert(f.writes.empty());                                           // looking changes nothing

    // the interrupt routine: ours is cleared and handed on; a status bit without its enable bit, or of a neighbour,
    // stays as it is
    const uint32_t other = p.bit == 1 ? 2 : 1;
    f.reg[{p.bar, p.is}] = p.bit | other;
    f.reg[{p.bar, p.ie}] = p.bit;
    assert(pchgpio_intr(&regs, f.d, took, &f) == 1);
    assert(f.seen == std::vector<int>{pin});
    assert((f.reg[{p.bar, p.is}] == other) && (f.reg[{p.bar, p.ie}] == p.bit));
    assert(f.writes.size() == 1);
    f.seen.clear();
    assert(pchgpio_intr(&regs, f.d, took, &f) == 0 && f.seen.empty() && f.writes.size() == 1);
}

static void checkConf() {
    // Level, ActiveLow: level, inverted; the rest of the pad's configuration is kept, the input buffer is on
    const uint32_t keep = 0x44000000 & ~PCHGPIO_CONF_RXEV_MASK;
    assert(pchgpio_intr_conf(0x44000000 | PCHGPIO_CONF_TXDIS | PCHGPIO_CONF_RXDIS, LR_GPIO_LEVEL | LR_GPIO_ACTLO) ==
           (keep | PCHGPIO_CONF_TXDIS | PCHGPIO_CONF_RXINV));
    assert(pchgpio_intr_conf(PCHGPIO_CONF_RXINV | PCHGPIO_CONF_RXEV_EDGE, LR_GPIO_LEVEL | LR_GPIO_ACTHI) == 0);
    assert(pchgpio_intr_conf(0, LR_GPIO_EDGE | LR_GPIO_ACTHI) == PCHGPIO_CONF_RXEV_EDGE);
    assert(pchgpio_intr_conf(0, LR_GPIO_EDGE | LR_GPIO_ACTLO) == (PCHGPIO_CONF_RXEV_EDGE | PCHGPIO_CONF_RXINV));
    assert(pchgpio_intr_conf(0, LR_GPIO_EDGE | LR_GPIO_ACTBOTH) == PCHGPIO_CONF_RXEV_MASK);
    assert(!pchgpio_is_edge(LR_GPIO_LEVEL | LR_GPIO_ACTLO) && pchgpio_is_edge(LR_GPIO_EDGE | LR_GPIO_ACTLO) &&
           pchgpio_is_edge(LR_GPIO_ACTBOTH));
    // GpioInt's "wake" and "shared" bits aren't trigger bits
    assert(pchgpio_intr_conf(0, LR_GPIO_ACTLO | 0x18) == PCHGPIO_CONF_RXINV);
}

static void checkStorm() {
    struct pchgpio_storm s = {};
    // somebody else's interrupts on the shared line, 500 a second for a minute: nothing
    for (int i = 0; i < 30000; i++) assert(!pchgpio_storm(&s, 0, i / 500));
    // a storm with our pin in between: the pin's own mask deals with it
    for (int i = 0; i < 100000; i++) assert(!pchgpio_storm(&s, i % 100 == 0, 100));
    // nothing of ours, 6000 a second as measured in a VM: given up within the first second, once
    int given = 0, after = 0;
    for (int i = 0; i < 60000; i++) { if (pchgpio_storm(&s, 0, 200 + i / 6000)) given++, after = i; }
    assert(given == 1 && after < 6000);
}

int main() {
    checkTables();
    checkPins();
    checkKnown();
    for (int i = 0; i < PCHGPIO_NDEVICES; i++) {
        const pchgpio_device *d = pchgpio_devices[i].device;
        for (int k = 0; k < d->ngroups; k++) checkPad(pchgpio_devices[i].hid, d->groups[k].gpiobase + 9 % (d->groups[k].limit - d->groups[k].base + 1));
    }
    checkConf();
    checkStorm();
    puts("pchgpio: ok");
}
