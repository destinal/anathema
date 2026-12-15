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
 *   $OpenBSD: if_em.c,v 1.389 2026/12/07 20:13:43 jan Exp $ (Copyright (c) 2001-2003, Intel Corporation, same terms)
 *     em_flush_tx_ring, em_flush_rx_ring, em_flush_desc_rings
 * Changes: C++ for the kext and the freestanding test, no shadow RAM (read only), the PCH generations reduced to the
 * two flash interfaces (16-bit registers in BAR1 before Sunrise Point, 32-bit registers at BAR0 + 0xE000 after),
 * the PCI config read of the descriptor ring status passed in by the caller.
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
