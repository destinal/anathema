/* BAR0 and descriptor operations shared by the kext and the freestanding QEMU test.
 * The includer provides IODelay, IOSleep and LOG. */
#pragma once
#include "regs.h"
#include "pch_em.h"

enum { kTxKickEvery = 32 };
enum { kNumTx = 256, kNumRx = 256, kBufSize = 2048, kRingBytes = 4096, kMaxFrame = 1522, kMaxMulticast = 64 };

/* in order: the PCH generations compare (82577/82578 on Ibex Peak, 82579 on Cougar/Panther Point, then I217/I219) */
enum Mac { kMac82540, kMac82574, kMacPCH, kMacPCH2, kMacLPT, kMacSPT, kMacCNP };

struct GbeHardware {
    volatile uint8_t *regs;
    Mac mac;
    uint16_t devId;     /* PCI device ID, for the PCH parts without ULP */
    PchFlash nvm;       /* PCH: the GbE flash region's registers (nvm.base NULL: not mapped) */
    uint8_t pciRev;     /* PCI revision ID (an 82577 workaround depends on it) */
    PchPhy phy;         /* PCH: the PHY behind the MAC, from its ID */
    uint32_t phyRev;
    bool nvmK1;         /* PCH: NVM word 0x1B bit 0, K1 enabled by the platform */

    bool isPch() const { return mac != kMac82540 && mac != kMac82574; }
    /* the GbE flash registers have a BAR of their own (BAR1) before Sunrise Point */
    bool flashInBar1() const { return mac == kMacPCH || mac == kMacPCH2 || mac == kMacLPT; }
    uint32_t rr(uint32_t r) const { return *(volatile uint32_t *)(regs + r); }
    void wr(uint32_t r, uint32_t v) { *(volatile uint32_t *)(regs + r) = v; }
    void flush() { (void)rr(R_STATUS); }

    bool poll(uint32_t reg, uint32_t mask, uint32_t want, uint32_t ms) {
        for (uint32_t i = 0; i <= ms * 10; i++) {
            if ((rr(reg) & mask) == want) return true;
            IODelay(100);
        }
        return false;
    }

    bool acquireSwflag() {
        if (!poll(R_EXTCNF_CTRL, EXTCNF_SWFLAG, 0, 100)) { LOG("SWFLAG stuck held"); return false; }
        wr(R_EXTCNF_CTRL, rr(R_EXTCNF_CTRL) | EXTCNF_SWFLAG);
        if (!poll(R_EXTCNF_CTRL, EXTCNF_SWFLAG, EXTCNF_SWFLAG, 1000)) {
            releaseSwflag();
            LOG("could not take SWFLAG (FWSM 0x%08x)", rr(R_FWSM));
            return false;
        }
        return true;
    }

    void releaseSwflag() { wr(R_EXTCNF_CTRL, rr(R_EXTCNF_CTRL) & ~EXTCNF_SWFLAG); }

    bool mdicRead(uint32_t addr, uint32_t reg, uint16_t *val) {
        wr(R_MDIC, (reg << MDIC_REG_SHIFT) | (addr << MDIC_PHY_SHIFT) | MDIC_OP_READ);
        uint32_t v = 0;
        for (int i = 0; i < 640; i++) {
            IODelay(50);
            v = rr(R_MDIC);
            if (v & MDIC_READY) break;
        }
        if (isPch()) IODelay(100);   /* back-to-back MDIC cycles can corrupt the Kumeran in-band link */
        if (!(v & MDIC_READY) || (v & MDIC_ERROR)) return false;
        *val = v & MDIC_DATA_MASK;
        return true;
    }

    bool mdicWrite(uint32_t addr, uint32_t reg, uint16_t val) {
        wr(R_MDIC, val | (reg << MDIC_REG_SHIFT) | (addr << MDIC_PHY_SHIFT) | MDIC_OP_WRITE);
        uint32_t v = 0;
        for (int i = 0; i < 640; i++) {
            IODelay(50);
            v = rr(R_MDIC);
            if (v & MDIC_READY) break;
        }
        if (isPch()) IODelay(100);
        return (v & MDIC_READY) && !(v & MDIC_ERROR);
    }

    /* reg is PHY_REG(page, offset). Both discrete controllers use page 0 here. */
    bool phyRead(uint32_t reg, uint16_t *val) {
        uint32_t page = PHY_PAGE(reg), off = PHY_OFF(reg), addr = 1;
        if (isPch()) {
            addr = page >= HV_PAGE_BASE_HI ? HV_PHY_ADDR_HI : HV_PHY_ADDR;
            if (page == HV_PAGE_BASE_HI) page = 0;
            if (off > 0xF && !mdicWrite(addr, HV_PAGE_SELECT, (uint16_t)(page << HV_PAGE_SHIFT))) return false;
        }
        return mdicRead(addr, off, val);
    }

    bool phyWrite(uint32_t reg, uint16_t val) {
        uint32_t page = PHY_PAGE(reg), off = PHY_OFF(reg), addr = 1;
        if (isPch()) {
            addr = page >= HV_PAGE_BASE_HI ? HV_PHY_ADDR_HI : HV_PHY_ADDR;
            if (page == HV_PAGE_BASE_HI) page = 0;
            if (off > 0xF && !mdicWrite(addr, HV_PAGE_SELECT, (uint16_t)(page << HV_PAGE_SHIFT))) return false;
        }
        return mdicWrite(addr, off, val);
    }

    void disableInterrupts() {
        wr(R_IMC, 0xFFFFFFFF);
        flush();
        (void)rr(R_ICR);
    }

    void resetMac() {
        disableInterrupts();
        wr(R_RCTL, 0);
        wr(R_TCTL, TCTL_PSP);
        flush();
        IOSleep(10);

        if (mac == kMac82540) {
            /* Conventional PCI has no PCIe master-disable handshake, SWFLAG or EECD.AUTO_RD.
             * Keep CTRL a single 32-bit write and allow time for the automatic EEPROM reload. */
            wr(R_CTRL, rr(R_CTRL) | CTRL_RST);
            IOSleep(20);
            disableInterrupts();
            return;
        }
        wr(R_CTRL, rr(R_CTRL) | CTRL_GIO_MASTER_DIS);
        if (!poll(R_STATUS, STATUS_GIO_MASTER_EN, 0, 100)) LOG("PCIe master did not go idle");

        bool flag = acquireSwflag();
        wr(R_CTRL, rr(R_CTRL) | CTRL_RST);   /* MAC only: the PHY keeps the firmware's configuration */
        IOSleep(20);                         /* the PCH parts must not be touched while the reset runs */
        if (flag && (rr(R_EXTCNF_CTRL) & EXTCNF_SWFLAG)) releaseSwflag();
        if (mac == kMac82574 && !poll(R_EECD, R_EECD_AUTO_RD, R_EECD_AUTO_RD, 200)) LOG("EEPROM auto read did not finish");

        disableInterrupts();
    }

    void setupLink(uint16_t advertise, uint16_t advertise1000) {
        wr(R_CTRL, (rr(R_CTRL) | CTRL_SLU) & ~(CTRL_FRCSPD | CTRL_FRCDPX));
        if (mac != kMac82540 && !acquireSwflag()) return;
        phyWrite(MII_ANAR, advertise | ANAR_SEL_8023);   /* no PAUSE: flow control stays off */
        phyWrite(MII_GTCR, advertise1000);
        if (!phyWrite(MII_BMCR, BMCR_ANENABLE | BMCR_ANRESTART)) LOG("could not restart autonegotiation");
        if (mac != kMac82540) releaseSwflag();
    }

    /* PCH: the permanent address is words 0-2 of the GbE region in the platform flash, valid when words 0-0x3F
     * sum to 0xBABA. Takes SWFLAG: the management engine reads the same flash. */
    bool readNvmMac(uint8_t *out) {
        if (!nvm.base) return false;
        uint16_t w[EEPROM_CHECKSUM_REG + 1];
        if (!acquireSwflag()) return false;
        nvm.init(rr(E1000_STRAP));
        bool ok = nvm.readWords(0, EEPROM_CHECKSUM_REG + 1, w);
        releaseSwflag();
        if (!ok) { LOG("cannot read the GbE flash region"); return false; }
        uint16_t sum = 0;
        for (uint32_t i = 0; i <= EEPROM_CHECKSUM_REG; i++) sum = (uint16_t)(sum + w[i]);
        if (sum != EEPROM_SUM) { LOG("GbE flash region checksum 0x%04x, not 0xBABA", sum); return false; }
        uint8_t a[6] = {(uint8_t)w[0], (uint8_t)(w[0] >> 8), (uint8_t)w[1], (uint8_t)(w[1] >> 8),
                        (uint8_t)w[2], (uint8_t)(w[2] >> 8)};
        if ((a[0] & 1) || !(a[0] | a[1] | a[2] | a[3] | a[4] | a[5])) return false;
        for (unsigned i = 0; i < 6; i++) out[i] = a[i];
        nvmK1 = (w[E1000_NVM_K1_CONFIG] & E1000_NVM_K1_ENABLE) != 0;
        return true;
    }

    /* the hardware loads receive address 0 from the NVM at reset */
    bool readMac(uint8_t *out) {
        if (isPch()) {
            if (readNvmMac(out)) return true;
            LOG("no MAC address in the GbE flash region, using receive address 0");
        }
        uint32_t lo = rr(R_RAL0), hi = rr(R_RAH0);
        uint8_t a[6] = {(uint8_t)lo, (uint8_t)(lo >> 8), (uint8_t)(lo >> 16), (uint8_t)(lo >> 24),
                        (uint8_t)hi, (uint8_t)(hi >> 8)};
        bool valid = (hi & RAH_AV) && !(a[0] & 1) && (a[0] | a[1] | a[2] | a[3] | a[4] | a[5]);
        if (!valid && !isPch()) {
            const uint32_t shift = mac == kMac82540 ? EERD_82540_ADDR_SHIFT : EERD_ADDR_SHIFT;
            const uint32_t done = mac == kMac82540 ? EERD_82540_DONE : EERD_DONE;
            for (uint32_t i = 0; i < 3; i++) {
                wr(R_EERD, (i << shift) | EERD_START);
                if (!poll(R_EERD, done, done, 10)) return false;
                uint16_t w = (uint16_t)(rr(R_EERD) >> EERD_DATA_SHIFT);
                a[i * 2] = (uint8_t)w;
                a[i * 2 + 1] = (uint8_t)(w >> 8);
            }
            valid = !(a[0] & 1) && (a[0] | a[1] | a[2] | a[3] | a[4] | a[5]);
        }
        if (!valid) return false;
        for (unsigned i = 0; i < 6; i++) out[i] = a[i];
        return true;
    }

    /* ---- PCH (I217/I218/I219) */

    bool phyId(uint32_t *id) {
        uint16_t a = 0, b = 0;
        if (!phyRead(MII_PHYID1, &a) || !phyRead(MII_PHYID2, &b) || a == 0 || a == 0xFFFF) return false;
        *id = ((uint32_t)a << 16) | b;
        return true;
    }

    void kmrnWrite(uint32_t off, uint16_t val) {
        wr(R_KUMCTRLSTA, (off << KUM_OFFSET_SHIFT) | val);
        flush();
        IODelay(2);
    }

    uint16_t kmrnRead(uint32_t off) {
        wr(R_KUMCTRLSTA, (off << KUM_OFFSET_SHIFT) | KUM_REN);
        flush();
        IODelay(2);
        return (uint16_t)rr(R_KUMCTRLSTA);
    }

    /* power cycle the PCH PHY through the LANPHYPC pin */
    void toggleLanPhyPc() {
        uint32_t v = rr(R_FEXTNVM3);
        wr(R_FEXTNVM3, (v & ~FEXTNVM3_PHY_CFG_CNT_MASK) | FEXTNVM3_PHY_CFG_CNT_50MS);
        uint32_t ctrl = rr(R_CTRL);
        wr(R_CTRL, (ctrl | CTRL_LANPHYPC_OVR) & ~CTRL_LANPHYPC_VAL);
        flush();
        IODelay(10);
        wr(R_CTRL, ctrl & ~CTRL_LANPHYPC_OVR);
        flush();
        if (mac < kMacLPT) {   /* em_init_hw: the 82577/82578/82579 report nothing, wait 50 ms */
            IOSleep(50);
            return;
        }
        if (!poll(R_CTRL_EXT, CTRL_EXT_LPCD, CTRL_EXT_LPCD, 100)) LOG("PHY power cycle did not report done");
        IOSleep(30);
    }

    /* put the PHY <-> MAC link back on PCIe (it falls back to SMBus when the link is powered down). Caller holds SWFLAG.
     * The PHY only answers when the MAC uses the same mode: try PCIe first (a PHY that was just power cycled is there),
     * then SMBus, as em(4)'s em_disable_ulp_lpt_lp does. Forcing the MAC to SMBus first left a PCIe-mode PHY
     * unreachable for this step. */
    void unforceSmbus() {
        uint16_t v;
        bool ok = phyRead(HV_SMB_CTRL, &v);
        if (!ok) {
            wr(R_CTRL_EXT, rr(R_CTRL_EXT) | CTRL_EXT_FORCE_SMBUS);   /* reach the PHY over SMBus */
            flush();
            IOSleep(50);
            ok = phyRead(HV_SMB_CTRL, &v);
        }
        if (ok) phyWrite(HV_SMB_CTRL, v & ~HV_SMB_FORCE);
        else LOG("PHY does not answer on PCIe or SMBus");
        wr(R_CTRL_EXT, rr(R_CTRL_EXT) & ~CTRL_EXT_FORCE_SMBUS);
        flush();
    }

    /* Lynx Point LP and newer put an idle PHY into Ultra Low Power, where it ignores MDIO. I217-LM/V and I218-LM/V
     * (0x153a, 0x153b, 0x155a, 0x1559) have no ULP. With a management engine, ask it to wake the PHY; otherwise do it. */
    void exitUlp() {
        if (mac < kMacLPT) return;   /* the 82577/82578/82579 have no ULP */
        if (devId == 0x153a || devId == 0x153b || devId == 0x155a || devId == 0x1559) return;

        if (rr(R_FWSM) & FWSM_FW_VALID) {
            wr(R_H2ME, (rr(R_H2ME) & ~H2ME_ULP) | H2ME_ENFORCE);
            if (!poll(R_FWSM, FWSM_ULP_CFG_DONE, 0, 300)) LOG("ME did not leave ULP");
            wr(R_H2ME, rr(R_H2ME) & ~H2ME_ENFORCE);
            return;
        }
        if (!acquireSwflag()) return;
        toggleLanPhyPc();
        unforceSmbus();
        uint16_t v;
        if (phyRead(HV_PM_CTRL, &v)) phyWrite(HV_PM_CTRL, v | HV_PM_CTRL_K1_ENABLE);
        if (phyRead(I218_ULP_CONFIG1, &v)) {
            v &= ~(ULP_IND | ULP_STICKY | ULP_RESET_TO_SMBUS | ULP_WOL_HOST | ULP_INBAND_EXIT | ULP_EN_ULP_LANPHYPC |
                   ULP_DIS_CLR_STICKY | ULP_DIS_SMB_PERST);
            phyWrite(I218_ULP_CONFIG1, v);
            phyWrite(I218_ULP_CONFIG1, v | ULP_START);   /* commit */
        }
        wr(R_FEXTNVM7, rr(R_FEXTNVM7) & ~FEXTNVM7_DIS_SMB_PERST);
        releaseSwflag();
    }

    /* the firmware normally leaves the PHY reachable; recover if it did not */
    bool makePhyAccessible() {
        uint32_t id = 0;
        if (!acquireSwflag()) return false;
        bool ok = phyId(&id);
        if (!ok && !(rr(R_FWSM) & FWSM_FW_VALID)) {   /* with an ME present, power cycling the PHY is the ME's job */
            toggleLanPhyPc();
            ok = phyId(&id);
        }
        if (!ok && mac >= kMacLPT) {   /* before Lynx Point neither side can be forced to SMBus */
            unforceSmbus();
            ok = phyId(&id);
        }
        releaseSwflag();
        if (!ok) LOG("PHY does not answer on MDIO (FWSM 0x%08x CTRL_EXT 0x%08x)", rr(R_FWSM), rr(R_CTRL_EXT));
        if (ok) {
            phy = pchPhyType(id);
            phyRev = id & ~PHY_REVISION_MASK;
        }
        return ok;
    }

    /* the 82577/82578 and 82579 workarounds em(4) applies after every reset (pch_em.h). The PHY itself is not reset
     * here (see resetMac), except the 82578's soft reset that em_init_hw does to clear a receive buffer stall. */
    void pchPhyWorkarounds() {
        if (mac != kMacPCH && mac != kMacPCH2) return;
        if (!(rr(R_FWSM) & FWSM_RSPCIPHY)) return;   /* em_check_phy_reset_block: the ME owns the PHY */
        if (!acquireSwflag()) return;
        bool ok;
        if (mac == kMacPCH2) {
            ok = pchLvPhyWorkarounds(*this);
        } else {
            ok = pchHvPhyWorkarounds(*this, phy, phyRev, pciRev);
            if (ok && phy == kPhy82578) {
                /* the 82578 receive buffer stalls if wake-up is enabled in host and ME: reading BM_WUC clears the
                 * host wake-up bit, then a PHY reset empties the buffer (em_init_hw, em_phy_reset) */
                uint16_t v, bmcr;
                pchWakeupRegRead(*this, BM_WUC, &v);
                if (phyRead(MII_BMCR, &bmcr)) phyWrite(MII_BMCR, bmcr | BMCR_RESET);
                IOSleep(10);
                ok = pchHvPhyWorkarounds(*this, phy, phyRev, pciRev);
            }
        }
        releaseSwflag();
        if (!ok) LOG("PHY workarounds failed (PHY %08x)", (unsigned)phy);
    }

    void configurePch() {
        wr(R_CTRL_EXT, rr(R_CTRL_EXT) | CTRL_EXT_BIT22);
        wr(R_TXDCTL0, rr(R_TXDCTL0) | TXDCTL_BIT22);
        wr(R_TXDCTL1, rr(R_TXDCTL1) | TXDCTL_BIT22);
        wr(R_TARC0, rr(R_TARC0) | (1u << 23) | (1u << 24) | (1u << 26) | (1u << 27));
        uint32_t tarc1 = rr(R_TARC1) | (1u << 24) | (1u << 26) | (1u << 30);
        wr(R_TARC1, tarc1 & ~(1u << 28));   /* TCTL.MULR is set */
        /* IPv6 extension header parsing and NFS filtering can hang the receive unit (errata) */
        wr(R_RFCTL, rr(R_RFCTL) | RFCTL_NFSW_DIS | RFCTL_NFSR_DIS | RFCTL_IPV6_EX_DIS | RFCTL_NEW_IPV6_EXT_DIS);
        if (mac >= kMacLPT) {   /* packet buffer ECC, from Lynx Point on */
            wr(R_PBECCSTS, rr(R_PBECCSTS) | PBECCSTS_ECC_EN);
            wr(R_CTRL, rr(R_CTRL) | CTRL_MEHE);
        }
        if (mac == kMacPCH) wr(R_CRC_OFFSET, 0x65656565);   /* em_reset_hw: noise shows as CRC errors, not bad packets */
        if (mac == kMacSPT) {   /* Sunrise Point transmit hang: allow two outstanding requests, not three */
            wr(R_IOSFPC, rr(R_IOSFPC) | IOSFPC_SPT_HANG_FIX);
            wr(R_TARC0, (rr(R_TARC0) & ~TARC0_CB_MULTIQ_MASK) | TARC0_CB_MULTIQ_2REQ);
            wr(R_FEXTNVM11, rr(R_FEXTNVM11) | FEXTNVM11_DIS_MULR_FIX);
        }
        /* longest Kumeran in-band timeouts */
        kmrnWrite(KUM_TIMEOUTS, 0xFFFF);
        kmrnWrite(KUM_INBAND_PARAM, kmrnRead(KUM_INBAND_PARAM) | 0x3F);
    }

    /* LPLU and "gigabit disable" are set by firmware for sleep states: clear them so we negotiate full speed */
    void clearLowPower() {
        wr(R_PHY_CTRL, rr(R_PHY_CTRL) &
           ~(PHY_CTRL_D0A_LPLU | PHY_CTRL_NOND0A_LPLU | PHY_CTRL_NOND0A_GBE_DIS | PHY_CTRL_GBE_DIS));
        uint16_t v;
        if (!acquireSwflag()) return;
        if (mac == kMacPCH && (rr(R_EXTCNF_CTRL) & E1000_EXTCNF_CTRL_OEM_WRITE_ENABLE)) {
            releaseSwflag();   /* em_oem_bits_config_pchlan: the hardware writes the OEM bits from the NVM */
            return;
        }
        if (phyRead(HV_OEM_BITS, &v)) {
            v &= ~(HV_OEM_LPLU | HV_OEM_GBE_DIS);
            if (rr(R_FWSM) & FWSM_RSPCIPHY) v |= HV_OEM_RESTART_AN;   /* only when the ME is not blocking PHY resets */
            phyWrite(HV_OEM_BITS, v);
            IOSleep(10);
        } else {
            LOG("cannot read the PHY's OEM bits");
        }
        releaseSwflag();
    }

    /* K1 is the Kumeran link's power saving state. On Lynx Point it drops packets at gigabit, so keep it off there.
     * The new setting is latched by briefly forcing the MAC speed. Caller holds SWFLAG. */
    void setK1(bool on) {
        uint16_t v = kmrnRead(KUM_K1_CONFIG);
        kmrnWrite(KUM_K1_CONFIG, on ? (v | KUM_K1_ENABLE) : (v & ~KUM_K1_ENABLE));
        IODelay(20);
        uint32_t ctrl = rr(R_CTRL), ext = rr(R_CTRL_EXT);
        wr(R_CTRL, (ctrl & ~CTRL_SPD_MASK) | CTRL_FRCSPD);
        wr(R_CTRL_EXT, ext | CTRL_EXT_SPD_BYPS);
        flush();
        IODelay(20);
        wr(R_CTRL, ctrl);
        wr(R_CTRL_EXT, ext);
        flush();
        IODelay(20);
    }

    /* on a link change: K1 and the per-generation link workarounds (em_check_for_link) */
    void pchLinkChanged(bool up, uint32_t speed) {
        if (!acquireSwflag()) return;
        if (mac == kMacPCH) {
            pchK1GigWorkaroundHv(*this, phy, up, nvmK1);
            if (up && phy == kPhy82578) pchLinkStallWorkaroundHv(*this);
        } else if (mac == kMacPCH2) {
            if (up) pchK1WorkaroundLv(*this);
        } else if (up) {
            setK1(!(mac == kMacLPT && speed == 1000));
        }
        releaseSwflag();
    }

    /* the PCH bring-up after a MAC reset */
    void startPch() {
        exitUlp();
        makePhyAccessible();
        pchPhyWorkarounds();
        configurePch();
        clearLowPower();
    }

    void writeRar0(const uint8_t *a) {
        wr(R_RAL0, a[0] | (a[1] << 8) | (a[2] << 16) | ((uint32_t)a[3] << 24));
        flush();
        wr(R_RAH0, a[4] | (a[5] << 8) | RAH_AV);
        flush();
    }

    void writeFilters(const uint32_t *mta, uint32_t mtaRegs, bool promisc, bool allMulti, bool enabled) {
        for (uint32_t i = 0; i < mtaRegs; i++) wr(R_MTA + i * 4, mta[i]);
        uint32_t rctl = RCTL_BAM | RCTL_SZ_2048 | RCTL_SECRC | RCTL_RDMTS_HALF;
        if (promisc) rctl |= RCTL_UPE | RCTL_MPE;
        if (allMulti) rctl |= RCTL_MPE;
        if (enabled) rctl |= RCTL_EN;
        wr(R_RCTL, rctl);
        flush();
    }

    void programRings(uint64_t txBase, uint64_t rxBase) {
        __sync_synchronize();

        wr(R_TDBAL, (uint32_t)txBase);
        wr(R_TDBAH, (uint32_t)(txBase >> 32));
        wr(R_TDLEN, kNumTx * sizeof(TxDesc));
        wr(R_TDH, 0);
        wr(R_TDT, 0);
        wr(R_TIDV, 0);
        wr(R_TADV, 0);
        /* write each descriptor back as soon as it is sent */
        wr(R_TXDCTL0, (rr(R_TXDCTL0) & ~(TXDCTL_WTHRESH_MASK | TXDCTL_PTHRESH_MASK)) | TXDCTL_GRAN | (1u << 16) | 31 |
                      (isPch() ? TXDCTL_BIT22 : 0));
        wr(R_TIPG, 8 | (8 << 10) | (6 << 20));   /* IEEE 802.3 copper inter-packet gap */
        uint32_t tctl = TCTL_EN | TCTL_PSP | TCTL_RTLC | (15 << TCTL_CT_SHIFT) | (63 << TCTL_COLD_SHIFT);
        if (mac != kMac82540) tctl |= TCTL_MULR;   /* reserved on 82540 */
        wr(R_TCTL, tctl);

        wr(R_RCTL, 0);
        wr(R_RDBAL, (uint32_t)rxBase);
        wr(R_RDBAH, (uint32_t)(rxBase >> 32));
        wr(R_RDLEN, kNumRx * sizeof(RxDesc));
        wr(R_RDH, 0);
        wr(R_RDT, 0);
        wr(R_RDTR, 0);
        wr(R_RADV, 0);
        wr(R_ITR, 488);   /* about 8000 interrupts per second at most */
        wr(R_RXCSUM, rr(R_RXCSUM) | RXCSUM_IPOFL | RXCSUM_TUOFL);
    }

    void submit(TxDesc *tx, uint32_t &txTail, uint64_t addr, uint16_t len) {
        queueTx(tx, txTail, addr, len);
        kickTx(txTail);
    }

    /* a descriptor without the doorbell (TDT): the output path rings it once per run of frames */
    void queueTx(TxDesc *tx, uint32_t &txTail, uint64_t addr, uint16_t len) {
        uint32_t i = txTail;
        tx[i].addr = addr;
        tx[i].length = len;
        tx[i].cso = 0;
        tx[i].css = 0;
        tx[i].special = 0;
        tx[i].status = 0;
        tx[i].cmd = TXC_EOP | TXC_IFCS | TXC_RS;
        txTail = (i + 1) % kNumTx;
    }

    void kickTx(uint32_t txTail) {
        __sync_synchronize();
        wr(R_TDT, txTail);
    }

    uint32_t claimInterrupt(bool msi) {
        /* A shared IRQ can arrive while our work loop has interrupts masked. Leave
         * latched causes alone then. Reading ICR can acknowledge them. */
        uint32_t mask = msi ? 0xFFFFFFFFu : (rr(R_IMS) & INT_ENABLE_MASK);
        if (!mask) return 0;
        uint32_t icr = rr(R_ICR);   /* reading clears */
        if (icr == 0xFFFFFFFF || !(icr & mask)) return 0;
        /* 82540 has no INT_ASSERTED. QEMU's 82574 can set it even for masked causes. */
        if (!msi && mac != kMac82540 && !(icr & ICR_INT_ASSERTED)) return 0;
        wr(R_IMC, 0xFFFFFFFF);
        return icr;
    }
};
