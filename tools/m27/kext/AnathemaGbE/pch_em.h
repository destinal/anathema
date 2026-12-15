/*******************************************************************************

  Copyright (c) 2001-2005, Intel Corporation
  All rights reserved.

  Redistribution and use in source and binary forms, with or without
  modification, are permitted provided that the following conditions are met:

   1. Redistributions of source code must retain the above copyright notice,
      this list of conditions and the following disclaimer.

   2. Redistributions in binary form must reproduce the above copyright
      notice, this list of conditions and the following disclaimer in the
      documentation and/or other materials provided with the distribution.

   3. Neither the name of the Intel Corporation nor the names of its
      contributors may be used to endorse or promote products derived from
      this software without specific prior written permission.

  THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
  AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
  IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
  ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
  LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
  CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
  SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
  INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
  CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
  ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
  POSSIBILITY OF SUCH DAMAGE.

*******************************************************************************/

/* Ported to AnathemaGbE from OpenBSD's em(4):
 *   $OpenBSD: if_em_hw.c,v 1.129 2026/08/14 07:21:33 jsg Exp $
 *     em_ich8_cycle_init, em_ich8_flash_cycle, em_read_ich8_data, em_read_ich8_data32,
 *     em_valid_nvm_bank_detect_ich8lan, em_read_eeprom_ich8, em_read_eeprom_spt, and the GbE flash geometry from
 *     em_init_eeprom_params (GFPREG on Lynx Point, STRAP from Sunrise Point on)
 *     and for the 82577/82578 (PCH) and 82579 (PCH2): em_set_mdio_slow_mode_hv, em_hv_phy_workarounds_ich8lan,
 *     em_lv_phy_workarounds_ich8lan, em_k1_gig_workaround_hv, em_k1_workaround_lv, em_link_stall_workaround_hv,
 *     em_configure_k1_ich8lan (already in hardware.h as setK1), em_access_phy_wakeup_reg_bm (read only), the
 *     LANPHYPC toggle of em_init_hw (50 ms, no LPCD before Lynx Point) and the 82578 receive-stall reset of em_init_hw
 *   $OpenBSD: if_em.c,v 1.389 2026/12/07 20:13:43 jan Exp $ (Copyright (c) 2001-2003, Intel Corporation, same terms)
 *     em_flush_tx_ring, em_flush_rx_ring, em_flush_desc_rings
 * Changes: C++ for the kext and the freestanding test, no shadow RAM (read only), the PCH generations reduced to the
 * two flash interfaces (16-bit registers in BAR1 before Sunrise Point, 32-bit registers at BAR0 + 0xE000 after),
 * the PCI config read of the descriptor ring status passed in by the caller. The PHY workarounds are templates over
 * the caller's register/MDIO object; em_k1_workaround_lv tests the HV_M_STATUS bits on HV_M_STATUS (register 26,
 * as the bits are defined), where em(4) reads them from BM_CS_STATUS (register 17, the 82579's EMI data port).
 *
 * Why: on the PCH parts the MAC address and the LAN settings live in the GbE region of the platform's SPI flash, not
 * in an EEPROM; and an I219 whose descriptor rings are not empty when the MAC is reset can hang until a PCI reset. */
#pragma once
#include "regs.h"

#define ICH_FLASH_GFPREG           0x0000
#define ICH_FLASH_HSFSTS           0x0004
#define ICH_FLASH_HSFCTL           0x0006
#define ICH_FLASH_FADDR            0x0008
#define ICH_FLASH_FDATA0           0x0010
#define ICH_FLASH_LINEAR_ADDR_MASK 0x00FFFFFF
#define ICH_FLASH_SECTOR_SIZE      4096
#define ICH_GFPREG_BASE_MASK       0x1FFF
#define ICH_FLASH_COMMAND_TIMEOUT  5000     /* microseconds */
#define ICH_FLASH_CYCLE_REPEAT_COUNT 10
#define ICH_CYCLE_READ             0
#define E1000_ICH_NVM_SIG_WORD     0x13
#define E1000_ICH_NVM_VALID_SIG_MASK 0xC0
#define E1000_ICH_NVM_SIG_VALUE    0x80
#define EEPROM_CHECKSUM_REG        0x003F
#define EEPROM_SUM                 0xBABA
#define E1000_SPT_FLASH_OFFSET     0xE000
#define E1000_STRAP                0x0000C

/* HSFSTS bits */
#define HSFSTS_FLCDONE   0x0001
#define HSFSTS_FLCERR    0x0002
#define HSFSTS_DAEL      0x0004
#define HSFSTS_FLCINPROG 0x0020
#define HSFSTS_FLDESVALID 0x4000
/* HSFCTL bits */
#define HSFCTL_FLCGO     0x0001
#define HSFCTL_FLCYCLE_SHIFT 1
#define HSFCTL_FLCYCLE_MASK  0x0006
#define HSFCTL_FLDBCOUNT_SHIFT 8
#define HSFCTL_FLDBCOUNT_MASK  0x0300

#define PCICFG_DESC_RING_STATUS 0xe4
#define FLUSH_DESC_REQUIRED     0x100

struct PchFlash {
    volatile uint8_t *base;     /* the flash register block: BAR1 (LPT) or BAR0 + 0xE000 (SPT and later) */
    bool spt;                   /* 32-bit register access only */
    uint32_t flashBaseAddr;     /* linear flash address of the GbE region */
    uint32_t bankWords;         /* one bank, in 16-bit words */

    uint16_t rd16(uint32_t r) const { return *(volatile uint16_t *)(base + r); }
    uint32_t rd32(uint32_t r) const { return *(volatile uint32_t *)(base + r); }
    void wr16(uint32_t r, uint16_t v) { *(volatile uint16_t *)(base + r) = v; }
    void wr32(uint32_t r, uint32_t v) { *(volatile uint32_t *)(base + r) = v; }

    uint16_t status() const { return spt ? (uint16_t)(rd32(ICH_FLASH_HSFSTS) & 0xFFFF) : rd16(ICH_FLASH_HSFSTS); }
    void writeStatus(uint16_t v) { if (spt) wr32(ICH_FLASH_HSFSTS, v); else wr16(ICH_FLASH_HSFSTS, v); }
    uint16_t control() const { return spt ? (uint16_t)(rd32(ICH_FLASH_HSFSTS) >> 16) : rd16(ICH_FLASH_HSFCTL); }
    void writeControl(uint16_t v) { if (spt) wr32(ICH_FLASH_HSFSTS, (uint32_t)v << 16); else wr16(ICH_FLASH_HSFCTL, v); }

    /* from em_init_eeprom_params: GFPREG (in the flash BAR) before Sunrise Point, the STRAP NVM size after */
    void init(uint32_t strap) {
        if (spt) {
            flashBaseAddr = 0;
            uint32_t size = (((strap >> 1) & 0x1f) + 1) * 4096;
            bankWords = size / 4;
        } else {
            uint32_t gfpreg = rd32(ICH_FLASH_GFPREG);
            flashBaseAddr = (gfpreg & ICH_GFPREG_BASE_MASK) * ICH_FLASH_SECTOR_SIZE;
            uint32_t sectors = ((gfpreg >> 16) & ICH_GFPREG_BASE_MASK) + 1 - (gfpreg & ICH_GFPREG_BASE_MASK);
            bankWords = sectors * ICH_FLASH_SECTOR_SIZE / (2 * sizeof(uint16_t));
        }
    }

    /* em_ich8_cycle_init */
    bool cycleInit() {
        uint16_t hsfsts = status();
        if (!(hsfsts & HSFSTS_FLDESVALID)) return false;   /* flash descriptor invalid */
        hsfsts |= HSFSTS_FLCERR | HSFSTS_DAEL;              /* write one to clear */
        writeStatus(hsfsts);
        if (hsfsts & HSFSTS_FLCINPROG) {
            uint32_t i = 0;
            for (; i < ICH_FLASH_COMMAND_TIMEOUT; i++) {
                hsfsts = status();
                if (!(hsfsts & HSFSTS_FLCINPROG)) break;
                IODelay(1);
            }
            if (i == ICH_FLASH_COMMAND_TIMEOUT) return false;   /* flash controller busy */
        }
        writeStatus(hsfsts | HSFSTS_FLCDONE);
        return true;
    }

    /* em_ich8_flash_cycle */
    bool cycle() {
        writeControl(control() | HSFCTL_FLCGO);
        uint16_t hsfsts = 0;
        for (uint32_t i = 0; i < ICH_FLASH_COMMAND_TIMEOUT; i++) {
            hsfsts = status();
            if (hsfsts & HSFSTS_FLCDONE) break;
            IODelay(1);
        }
        return (hsfsts & HSFSTS_FLCDONE) && !(hsfsts & HSFSTS_FLCERR);
    }

    /* em_read_ich8_data (size 1 or 2, Lynx Point) and em_read_ich8_data32 (size 4, Sunrise Point and later).
     * index is a byte offset in the GbE region. */
    bool readData(uint32_t index, uint32_t size, uint32_t *data) {
        if (index > ICH_FLASH_LINEAR_ADDR_MASK) return false;
        uint32_t linear = (index & ICH_FLASH_LINEAR_ADDR_MASK) + flashBaseAddr;
        for (uint32_t count = 0; count <= ICH_FLASH_CYCLE_REPEAT_COUNT; count++) {
            IODelay(1);
            if (!cycleInit()) return false;
            uint16_t ctl = control() & ~(HSFCTL_FLDBCOUNT_MASK | HSFCTL_FLCYCLE_MASK);
            ctl |= (uint16_t)(((size - 1) << HSFCTL_FLDBCOUNT_SHIFT) | (ICH_CYCLE_READ << HSFCTL_FLCYCLE_SHIFT));
            writeControl(ctl);
            wr32(ICH_FLASH_FADDR, linear);
            if (cycle()) {
                uint32_t v = rd32(ICH_FLASH_FDATA0);
                *data = size == 1 ? (v & 0xFF) : size == 2 ? (v & 0xFFFF) : v;
                return true;
            }
            uint16_t hsfsts = status();
            if (hsfsts & HSFSTS_FLCERR) continue;           /* repeat for some time before giving up */
            if (!(hsfsts & HSFSTS_FLCDONE)) return false;   /* cycle did not complete */
        }
        return false;
    }

    /* em_valid_nvm_bank_detect_ich8lan: word 0x13 bits 15:14 = 10b mark the valid bank */
    bool validBank(uint32_t *bank) {
        uint32_t v = 0, sig;
        *bank = 0;
        if (spt) {
            uint32_t act = E1000_ICH_NVM_SIG_WORD * 2, bank1 = bankWords * 2;
            if (!readData(act, 4, &v)) return false;
            sig = (v & 0xFF00) >> 8;
            if ((sig & E1000_ICH_NVM_VALID_SIG_MASK) == E1000_ICH_NVM_SIG_VALUE) return true;
            if (!readData(act + bank1, 4, &v)) return false;
            sig = (v & 0xFF00) >> 8;
            if ((sig & E1000_ICH_NVM_VALID_SIG_MASK) == E1000_ICH_NVM_SIG_VALUE) { *bank = 1; return true; }
            return false;
        }
        uint32_t act = E1000_ICH_NVM_SIG_WORD * 2 + 1, bank1 = bankWords * sizeof(uint16_t);
        if (!readData(act, 1, &v)) return false;
        if ((v & E1000_ICH_NVM_VALID_SIG_MASK) == E1000_ICH_NVM_SIG_VALUE) return true;
        if (!readData(act + bank1, 1, &v)) return false;
        if ((v & E1000_ICH_NVM_VALID_SIG_MASK) == E1000_ICH_NVM_SIG_VALUE) { *bank = 1; return true; }
        return false;
    }

    /* em_read_eeprom_ich8 / em_read_eeprom_spt without the shadow RAM. Caller holds SWFLAG. */
    bool readWords(uint16_t offset, uint16_t words, uint16_t *data) {
        uint32_t bank = 0;
        if (!validBank(&bank)) bank = 0;   /* could not detect a valid bank: assume bank 0 */
        uint32_t bankOffset = bank * (bankWords * 2);
        if (!spt) {
            for (uint16_t i = 0; i < words; i++) {
                uint32_t w;
                if (!readData(bankOffset + (offset + i) * 2, 2, &w)) return false;
                data[i] = (uint16_t)w;
            }
            return true;
        }
        for (uint16_t i = 0, add; i < words; i += add) {
            uint32_t act, dword;
            if ((offset + i) % 2) { add = 1; act = bankOffset + (offset + i - 1) * 2; }
            else { add = 2; act = bankOffset + (offset + i) * 2; }
            if (!readData(act, 4, &dword)) return false;
            data[i] = add == 1 ? (uint16_t)(dword >> 16) : (uint16_t)(dword & 0xFFFF);
            if (add == 1 || words - i == 1) continue;
            data[i + 1] = (uint16_t)(dword >> 16);
        }
        return true;
    }
};

/* em_flush_tx_ring / em_flush_rx_ring / em_flush_desc_rings, for Sunrise Point and later. hangState is the PCI config
 * word at PCICFG_DESC_RING_STATUS, read by the caller before and after the transmit flush. */
template <class Hw, class ReadHang>
void pchFlushDescRings(Hw &hw, ReadHang readHang, TxDesc *tx, uint32_t &txTail, uint32_t numTx, uint64_t dummyAddr) {
    hw.wr(R_FEXTNVM11, hw.rr(R_FEXTNVM11) | FEXTNVM11_DIS_MULR_FIX);
    uint32_t tdlen = hw.rr(R_TDLEN);
    if (!(readHang() & FLUSH_DESC_REQUIRED) || !tdlen) return;

    /* transmit: one 512-byte descriptor whose data is the ring itself; what goes out does not matter */
    hw.wr(R_TCTL, hw.rr(R_TCTL) | TCTL_EN);
    uint32_t i = txTail;
    tx[i].addr = dummyAddr;
    tx[i].length = 512;
    tx[i].cso = 0;
    tx[i].cmd = TXC_IFCS;
    tx[i].status = 0;
    tx[i].css = 0;
    tx[i].special = 0;
    __sync_synchronize();
    txTail = (i + 1) % numTx;
    hw.wr(R_TDT, txTail);
    hw.flush();
    IODelay(250);

    if (!(readHang() & FLUSH_DESC_REQUIRED)) return;
    /* receive: thresholds to 31/1 in descriptor units, and a brief enable to latch them */
    uint32_t rctl = hw.rr(R_RCTL);
    hw.wr(R_RCTL, rctl & ~RCTL_EN);
    hw.flush();
    IODelay(150);
    uint32_t rxdctl = (hw.rr(R_RXDCTL) & 0xffffc000) | 0x1F | (1u << 8) | RXDCTL_THRESH_UNIT_DESC;
    hw.wr(R_RXDCTL, rxdctl);
    hw.wr(R_RCTL, rctl | RCTL_EN);
    hw.flush();
    IODelay(150);
    hw.wr(R_RCTL, rctl & ~RCTL_EN);
}

/* ---- 82577/82578 (PCH, Ibex Peak) and 82579 (PCH2, Cougar/Panther Point) PHYs */

#define I82577_E_PHY_ID             0x01540050
#define I82578_E_PHY_ID             0x004DD040
#define I82579_E_PHY_ID             0x01540090
#define PHY_REVISION_MASK           0xFFFFFFF0

#define HV_KMRN_MODE_CTRL           PHY_REG(769, 16)
#define HV_KMRN_MDIO_SLOW           0x0400
#define BM_PORT_GEN_CFG             PHY_REG(769, 17)
#define BM_WUC_HOST_WU_BIT          (1 << 4)
#define HV_KMRN_FIFO_CTRLSTA        PHY_REG(770, 16)
#define HV_KMRN_LINK_STALL          PHY_REG(770, 19)
#define HV_MUX_DATA_CTRL            PHY_REG(776, 16)
#define HV_MUX_DATA_CTRL_GEN_TO_MAC 0x0400
#define HV_MUX_DATA_CTRL_FORCE_SPEED 0x0004
#define BM_CS_STATUS                17      /* 82578, MDIO address 2 */
#define BM_CS_STATUS_LINK_UP        0x0400
#define BM_CS_STATUS_RESOLVED       0x0800
#define BM_CS_STATUS_SPEED_MASK     0xC000
#define BM_CS_STATUS_SPEED_1000     0x8000
#define HV_M_STATUS                 26      /* 82577/82579, MDIO address 2 */
#define HV_M_STATUS_AUTONEG_COMPLETE 0x1000
#define HV_M_STATUS_SPEED_MASK      0x0300
#define HV_M_STATUS_SPEED_1000      0x0200
#define HV_M_STATUS_LINK_UP         0x0040
#define I82579_EMI_ADDR             0x10
#define I82579_EMI_DATA             0x11
#define I82579_MSE_THRESHOLD        0x084F
#define I82579_MSE_LINK_DOWN        0x2411
#define E1000_NVM_K1_CONFIG         0x1B
#define E1000_NVM_K1_ENABLE         0x1
#define E1000_FEXTNVM4_BEACON_DURATION_MASK  0x7
#define E1000_FEXTNVM4_BEACON_DURATION_8USEC 0x7
#define E1000_FEXTNVM4_BEACON_DURATION_16USEC 0x3
#define E1000_EXTCNF_CTRL_OEM_WRITE_ENABLE   0x00000008
#define E1000_EXTCNF_CTRL_GATE_PHY_CFG       0x00000080

enum PchPhy { kPhyI217, kPhy82577, kPhy82578, kPhy82579 };

static inline PchPhy pchPhyType(uint32_t id) {
    switch (id & PHY_REVISION_MASK) {
    case I82577_E_PHY_ID: return kPhy82577;
    case I82578_E_PHY_ID: return kPhy82578;
    case I82579_E_PHY_ID: return kPhy82579;
    default: return kPhyI217;
    }
}

/* em_set_mdio_slow_mode_hv */
template <class Hw> bool pchMdioSlowMode(Hw &hw) {
    uint16_t data;
    if (!hw.phyRead(HV_KMRN_MODE_CTRL, &data)) return false;
    return hw.phyWrite(HV_KMRN_MODE_CTRL, data | HV_KMRN_MDIO_SLOW);
}

static const uint16_t kHanksvilleInit[][2] = {   /* EMI address, value */
    {0x8823, 0x0018}, {0x8824, 0x0016}, {0x8825, 0x001A}, {0x888C, 0x0007}, {0x888D, 0x0007},
    {0x888E, 0x0007}, {0x8827, 0x0001}, {0x8835, 0x0001}, {0x8834, 0x0001}, {0x8833, 0x0002},
};

/* em_hv_phy_workarounds_ich8lan (82577/82578), after every PHY reset. pciRev is the PCI revision ID. Caller holds
 * SWFLAG; the 82578 soft reset of revision 1 is the BMCR reset em_phy_reset does for these PHYs. */
template <class Hw> bool pchHvPhyWorkarounds(Hw &hw, PchPhy phy, uint32_t phyRev, uint8_t pciRev) {
    if (!pchMdioSlowMode(hw)) return false;   /* before any other MDIO access */

    if (pciRev == 2 && phy == kPhy82577 && (phyRev == 2 || phyRev == 3)) {
        for (auto &w : kHanksvilleInit) {   /* Hanksville M PHY init for IEEE */
            hw.phyWrite(0x10, w[0]);
            hw.phyWrite(0x11, w[1]);
        }
    }
    if ((phy == kPhy82577 && (phyRev == 1 || phyRev == 2)) || (phy == kPhy82578 && phyRev == 1)) {
        if (!hw.phyWrite(PHY_REG(769, 25), 0x4431)) return false;      /* no early preamble */
        if (!hw.phyWrite(HV_KMRN_FIFO_CTRLSTA, 0xA204)) return false;  /* preamble tuning for SSC */
    }
    if (phy == kPhy82578 && phyRev < 2) {
        /* back to defaults: soft reset, then 0x3140 in the control register */
        uint16_t bmcr;
        if (hw.phyRead(MII_BMCR, &bmcr)) hw.phyWrite(MII_BMCR, bmcr | BMCR_RESET);
        IOSleep(10);
        if (!hw.phyWrite(MII_BMCR, 0x3140)) return false;
    }
    if (pciRev == 2 && phy == kPhy82577 && (phyRev == 2 || phyRev == 3)) {
        /* OEM (GbE) not operating after reset: restart autonegotiation, twice */
        if (!hw.phyWrite(PHY_REG(0, 25), 0x0400) || !hw.phyWrite(PHY_REG(0, 25), 0x0400)) return false;
    }
    if (!hw.mdicWrite(HV_PHY_ADDR_HI, HV_PAGE_SELECT, 0)) return false;   /* page 0 */

    /* link disconnects on a busy hub in half duplex */
    uint16_t data;
    if (!hw.phyRead(BM_PORT_GEN_CFG, &data)) return false;
    return hw.phyWrite(BM_PORT_GEN_CFG, data & 0x00FF);
}

/* em_lv_phy_workarounds_ich8lan (82579), after every PHY reset. Caller holds SWFLAG. */
template <class Hw> bool pchLvPhyWorkarounds(Hw &hw) {
    pchMdioSlowMode(hw);   /* before any other MDIO access */
    /* MSE threshold higher, so the link stays up when noise is high; drop it after 5 times over */
    return hw.phyWrite(I82579_EMI_ADDR, I82579_MSE_THRESHOLD) && hw.phyWrite(I82579_EMI_DATA, 0x0034) &&
           hw.phyWrite(I82579_EMI_ADDR, I82579_MSE_LINK_DOWN) && hw.phyWrite(I82579_EMI_DATA, 0x0005);
}

/* em_k1_gig_workaround_hv (82577/82578): K1 off at 1 Gb/s, else as the NVM says; the link stall fix. nvmK1 is NVM
 * word 0x1B bit 0. Caller holds SWFLAG; setK1 is em_configure_k1_ich8lan. */
template <class Hw> bool pchK1GigWorkaroundHv(Hw &hw, PchPhy phy, bool link, bool nvmK1) {
    bool k1 = nvmK1;
    uint16_t data;
    if (link) {
        if (phy == kPhy82578) {
            if (!hw.phyRead(BM_CS_STATUS, &data)) return false;
            data &= BM_CS_STATUS_LINK_UP | BM_CS_STATUS_RESOLVED | BM_CS_STATUS_SPEED_MASK;
            if (data == (BM_CS_STATUS_LINK_UP | BM_CS_STATUS_RESOLVED | BM_CS_STATUS_SPEED_1000)) k1 = false;
        }
        if (phy == kPhy82577) {
            if (!hw.phyRead(HV_M_STATUS, &data)) return false;
            data &= HV_M_STATUS_LINK_UP | HV_M_STATUS_AUTONEG_COMPLETE | HV_M_STATUS_SPEED_MASK;
            if (data == (HV_M_STATUS_LINK_UP | HV_M_STATUS_AUTONEG_COMPLETE | HV_M_STATUS_SPEED_1000)) k1 = false;
        }
        if (!hw.phyWrite(HV_KMRN_LINK_STALL, 0x0100)) return false;   /* link stall fix, link up */
    } else {
        if (!hw.phyWrite(HV_KMRN_LINK_STALL, 0x4100)) return false;   /* ... link down */
    }
    hw.setK1(k1);
    return true;
}

/* em_k1_workaround_lv (82579): the K1 beacon duration for the link speed. Caller holds SWFLAG. */
template <class Hw> bool pchK1WorkaroundLv(Hw &hw) {
    uint16_t data;
    if (!hw.phyRead(HV_M_STATUS, &data)) return false;
    if ((data & (HV_M_STATUS_LINK_UP | HV_M_STATUS_AUTONEG_COMPLETE)) ==
        (HV_M_STATUS_LINK_UP | HV_M_STATUS_AUTONEG_COMPLETE)) {
        uint32_t v = hw.rr(R_FEXTNVM4) & ~E1000_FEXTNVM4_BEACON_DURATION_MASK;
        v |= (data & HV_M_STATUS_SPEED_1000) ? E1000_FEXTNVM4_BEACON_DURATION_8USEC
                                              : E1000_FEXTNVM4_BEACON_DURATION_16USEC;
        hw.wr(R_FEXTNVM4, v);
    }
    return true;
}

/* em_link_stall_workaround_hv (82578): once the PHY has a gigabit link, flush the packet buffer the link partner may
 * have filled before the PHY saw the link. Sleeps 200 ms. Caller holds SWFLAG. */
template <class Hw> bool pchLinkStallWorkaroundHv(Hw &hw) {
    uint16_t data;
    if (hw.phyRead(MII_BMCR, &data) && (data & BMCR_LOOPBACK)) return true;
    if (!hw.phyRead(BM_CS_STATUS, &data)) return false;
    data &= BM_CS_STATUS_LINK_UP | BM_CS_STATUS_RESOLVED | BM_CS_STATUS_SPEED_MASK;
    if (data != (BM_CS_STATUS_LINK_UP | BM_CS_STATUS_RESOLVED | BM_CS_STATUS_SPEED_1000)) return true;
    IOSleep(200);
    if (!hw.phyWrite(HV_MUX_DATA_CTRL, HV_MUX_DATA_CTRL_GEN_TO_MAC | HV_MUX_DATA_CTRL_FORCE_SPEED)) return false;
    return hw.phyWrite(HV_MUX_DATA_CTRL, HV_MUX_DATA_CTRL_GEN_TO_MAC);
}

#define BM_WUC_PAGE                 800
#define BM_WUC_ENABLE_PAGE          769
#define BM_WUC_ENABLE_REG           17
#define BM_WUC_ENABLE_BIT           (1 << 2)
#define BM_WUC_ADDRESS_OPCODE       0x11
#define BM_WUC_DATA_OPCODE          0x12
#define BM_WUC                      1       /* page 800 register 1: wake-up control */

/* em_access_phy_wakeup_reg_bm, read: page 800 is reached through address/data opcodes once 769_17 bit 2 enables it.
 * Clearing 769_17 bit 4 (host wake-up) on the way is part of the sequence. Caller holds SWFLAG. */
template <class Hw> bool pchWakeupRegRead(Hw &hw, uint16_t reg, uint16_t *data) {
    uint16_t enable;
    hw.mdicWrite(HV_PHY_ADDR_HI, HV_PAGE_SELECT, BM_WUC_ENABLE_PAGE << HV_PAGE_SHIFT);
    if (!hw.mdicRead(HV_PHY_ADDR_HI, BM_WUC_ENABLE_REG, &enable)) return false;
    enable &= ~BM_WUC_HOST_WU_BIT;   /* first clear bit 4 to avoid a power state change */
    if (!hw.mdicWrite(HV_PHY_ADDR_HI, BM_WUC_ENABLE_REG, enable)) return false;
    if (!hw.mdicWrite(HV_PHY_ADDR_HI, BM_WUC_ENABLE_REG, enable | BM_WUC_ENABLE_BIT)) return false;
    hw.mdicWrite(HV_PHY_ADDR_HI, HV_PAGE_SELECT, BM_WUC_PAGE << HV_PAGE_SHIFT);
    if (!hw.mdicWrite(HV_PHY_ADDR_HI, BM_WUC_ADDRESS_OPCODE, reg)) return false;
    if (!hw.mdicRead(HV_PHY_ADDR_HI, BM_WUC_DATA_OPCODE, data)) return false;
    hw.mdicWrite(HV_PHY_ADDR_HI, HV_PAGE_SELECT, BM_WUC_ENABLE_PAGE << HV_PAGE_SHIFT);
    return hw.mdicWrite(HV_PHY_ADDR_HI, BM_WUC_ENABLE_REG, enable);   /* restore 769_17 bit 2 */
}
