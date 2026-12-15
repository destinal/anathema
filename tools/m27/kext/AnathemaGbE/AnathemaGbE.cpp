/* AnathemaGbE: Anathema's own Ethernet driver for Intel's PCH-integrated gigabit LAN (82577/82578 on Ibex Peak, 82579
 * on Cougar/Panther Point, I217/I218 on Lynx Point, I219 on Sunrise/Cannon Point) and the 82540EM / 82574L (QEMU
 * e1000 / e1000e). Written against Intel's public datasheets; the
 * PCH hardware workarounds follow the errata that Intel's open Linux driver documents (no code taken from it). The GbE
 * flash (NVM) reads, the Sunrise Point descriptor-ring flush and the 82577/82578/82579 PHY workarounds are ported from
 * OpenBSD's em(4): pch_em.h, BSD licence.
 *
 * Design: legacy descriptors, one TX and one RX ring, frames copied through preallocated contiguous DMA buffers
 * (no mbuf segment walking). The PHY is left as the firmware set it up and only autonegotiation is restarted, so the
 * driver never has to replay the PHY configuration stored in the platform flash. No TX checksum offload, no TSO, no
 * jumbo frames, no flow control. Over a system sleep the whole chip is set up again; no Wake on LAN. */
#include <IOKit/IOLib.h>
#include <IOKit/IOWorkLoop.h>
#include <IOKit/IOTimerEventSource.h>
#include <IOKit/IOFilterInterruptEventSource.h>
#include <IOKit/IOBufferMemoryDescriptor.h>
#include <IOKit/IODMACommand.h>
#include <IOKit/pci/IOPCIDevice.h>
#include <IOKit/network/IOEthernetController.h>
#include <IOKit/network/IOEthernetInterface.h>
#include <IOKit/network/IOGatedOutputQueue.h>
#include <IOKit/network/IONetworkMedium.h>
#include <sys/kpi_mbuf.h>
#include <net/kpi_interface.h>

#define LOG(fmt, ...) IOLog("AnathemaGbE: " fmt "\n", ##__VA_ARGS__)

#include "hardware.h"

struct DevId { uint16_t id; Mac mac; const char *name; };
static const DevId kDevices[] = {
    {0x100e, kMac82540, "82540EM"},
    {0x10d3, kMac82574, "82574L"}, {0x10f6, kMac82574, "82574LA"},
    {0x10ea, kMacPCH, "82577LM"}, {0x10eb, kMacPCH, "82577LC"}, {0x10ef, kMacPCH, "82578DM"}, {0x10f0, kMacPCH, "82578DC"},
    {0x1502, kMacPCH2, "82579LM"}, {0x1503, kMacPCH2, "82579V"},
    {0x153a, kMacLPT, "I217-LM"}, {0x153b, kMacLPT, "I217-V"}, {0x155a, kMacLPT, "I218-LM"}, {0x1559, kMacLPT, "I218-V"},
    {0x15a0, kMacLPT, "I218-LM"}, {0x15a1, kMacLPT, "I218-V"}, {0x15a2, kMacLPT, "I218-LM"}, {0x15a3, kMacLPT, "I218-V"},
    {0x156f, kMacSPT, "I219-LM"}, {0x1570, kMacSPT, "I219-V"}, {0x15b7, kMacSPT, "I219-LM"}, {0x15b8, kMacSPT, "I219-V"},
    {0x15b9, kMacSPT, "I219-LM"}, {0x15d6, kMacSPT, "I219-V"}, {0x15d7, kMacSPT, "I219-LM"}, {0x15d8, kMacSPT, "I219-V"},
    {0x15e3, kMacSPT, "I219-LM"},
    {0x15bb, kMacCNP, "I219-LM"}, {0x15bc, kMacCNP, "I219-V"}, {0x15bd, kMacCNP, "I219-LM"}, {0x15be, kMacCNP, "I219-V"},
    {0x15df, kMacCNP, "I219-LM"}, {0x15e0, kMacCNP, "I219-V"}, {0x15e1, kMacCNP, "I219-LM"}, {0x15e2, kMacCNP, "I219-V"},
    {0x0d4c, kMacCNP, "I219-LM"}, {0x0d4d, kMacCNP, "I219-V"}, {0x0d4e, kMacCNP, "I219-LM"}, {0x0d4f, kMacCNP, "I219-V"},
    {0x0d53, kMacCNP, "I219-LM"}, {0x0d55, kMacCNP, "I219-V"},
};

/* a physically contiguous, device-visible block */
struct DmaBlock {
    IOBufferMemoryDescriptor *md;
    IODMACommand *cmd;
    uint8_t *va;
    uint64_t pa;
};

class AnathemaGbE : public IOEthernetController {
    OSDeclareDefaultStructors(AnathemaGbE)

public:
    bool start(IOService *provider) override;
    void stop(IOService *provider) override;
    void free() override;

    bool createWorkLoop() override;
    IOWorkLoop *getWorkLoop() const override;
    IOOutputQueue *createOutputQueue() override;
    bool configureInterface(IONetworkInterface *netif) override;

    IOReturn enable(IONetworkInterface *netif) override;
    IOReturn disable(IONetworkInterface *netif) override;
    IOReturn registerWithPolicyMaker(IOService *policyMaker) override;
    IOReturn setPowerState(unsigned long state, IOService *policyMaker) override;
    UInt32 outputPacket(mbuf_t m, void *param) override;
    void kickTx(IOInterruptEventSource *src, int count);

    IOReturn getHardwareAddress(IOEthernetAddress *addr) override;
    IOReturn setHardwareAddress(const IOEthernetAddress *addr) override;
    IOReturn setPromiscuousMode(bool active) override;
    IOReturn setMulticastMode(bool active) override;
    IOReturn setMulticastList(IOEthernetAddress *addrs, UInt32 count) override;
    IOReturn getChecksumSupport(UInt32 *mask, UInt32 family, bool isOutput) override;
    IOReturn selectMedium(const IONetworkMedium *medium) override;
    const OSString *newVendorString() const override;
    const OSString *newModelString() const override;

private:
    IOPCIDevice *pci;
    IOMemoryMap *map, *flashMap;
    GbeHardware hw;
    const char *model;

    IOWorkLoop *workLoop;
    IOFilterInterruptEventSource *irq;
    IOTimerEventSource *timer;
    IOInterruptEventSource *kick;
    bool kickPending;
    IOEthernetInterface *netif;
    IOOutputQueue *queue;
    IONetworkStats *stats;
    OSDictionary *media;
    const IONetworkMedium *mediumAuto, *medium10h, *medium10f, *medium100h, *medium100f, *medium1000;

    DmaBlock txRing, rxRing, txBuf, rxBuf;
    TxDesc *tx;
    RxDesc *rx;
    uint32_t txHead, txTail, txKicked, rxNext;
    bool rxDropping;

    IOEthernetAddress macAddr;
    uint32_t mta[128];
    uint32_t mtaRegs;
    uint16_t advertise, advertise1000;
    volatile uint32_t pendingCause;
    bool enabled, promisc, allMulti, msi, asleep;
    bool linkUp;
    uint32_t linkSpeed;
    bool linkFull;

    uint32_t rr(uint32_t r) const { return hw.rr(r); }
    void wr(uint32_t r, uint32_t v) { hw.wr(r, v); }
    void flush() { hw.flush(); }

    bool allocDma(DmaBlock &b, size_t bytes);
    void freeDma(DmaBlock &b);

    void flushDescRings();
    void writeFilters();
    void initRings();
    void startHardware();
    void stopHardware();

    void checkLink();
    void reclaimTx();
    uint32_t txFree() const { return (txHead + kNumTx - txTail - 1) % kNumTx; }
    void receive();
    bool interruptFilter(IOFilterInterruptEventSource *src);
    void interrupt(IOInterruptEventSource *src, int count);
    void tick(IOTimerEventSource *src);
};

#define super IOEthernetController
OSDefineMetaClassAndStructors(AnathemaGbE, IOEthernetController)

/* ---- helpers */

bool AnathemaGbE::allocDma(DmaBlock &b, size_t bytes) {
    /* below 4 GiB so a mis-set high address register can never matter */
    b.md = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(kernel_task,
        kIODirectionInOut | kIOMemoryPhysicallyContiguous, bytes, 0x00000000FFFFF000ULL);
    if (!b.md || b.md->prepare() != kIOReturnSuccess) return false;
    b.cmd = IODMACommand::withSpecification(kIODMACommandOutputHost64, 64, 0, IODMACommand::kMapped, 0, 1);
    if (!b.cmd || b.cmd->setMemoryDescriptor(b.md) != kIOReturnSuccess) return false;
    UInt64 offset = 0;
    IODMACommand::Segment64 seg;
    UInt32 n = 1;
    if (b.cmd->gen64IOVMSegments(&offset, &seg, &n) != kIOReturnSuccess || n != 1 || seg.fLength < bytes) return false;
    b.va = (uint8_t *)b.md->getBytesNoCopy();
    b.pa = seg.fIOVMAddr;
    bzero(b.va, bytes);
    return true;
}

void AnathemaGbE::freeDma(DmaBlock &b) {
    if (b.cmd) { b.cmd->clearMemoryDescriptor(); b.cmd->release(); b.cmd = NULL; }
    if (b.md) { b.md->complete(); b.md->release(); b.md = NULL; }
    b.va = NULL;
}

/* Sunrise Point and later: empty the descriptor rings before a MAC reset, or the MAC can hang (OpenBSD em(4)'s
 * em_flush_desc_rings, ported in pch_em.h). The data of the dummy descriptor is the ring itself. */
void AnathemaGbE::flushDescRings() {
    if (hw.mac != kMacSPT && hw.mac != kMacCNP) return;
    if (!tx) return;
    IOPCIDevice *dev = pci;
    pchFlushDescRings(hw, [dev]() { return dev->configRead16(PCICFG_DESC_RING_STATUS); }, tx, txTail, kNumTx,
                      txRing.pa);
}

void AnathemaGbE::writeFilters() {
    hw.writeFilters(mta, mtaRegs, promisc, allMulti, enabled);
}

/* ---- rings */

void AnathemaGbE::initRings() {
    for (uint32_t i = 0; i < kNumRx; i++) {
        rx[i].addr = rxBuf.pa + i * kBufSize;
        rx[i].length = 0;
        rx[i].csum = 0;
        rx[i].status = 0;
        rx[i].errors = 0;
        rx[i].special = 0;
    }
    bzero(txRing.va, kRingBytes);
    txHead = txTail = txKicked = rxNext = 0;
    rxDropping = false;
}

void AnathemaGbE::startHardware() {
    flushDescRings();
    hw.resetMac();
    if (hw.mac != kMac82540) wr(R_CTRL_EXT, rr(R_CTRL_EXT) | CTRL_EXT_DRV_LOAD);
    if (hw.isPch()) hw.startPch();
    hw.writeRar0(macAddr.bytes);
    for (uint32_t r = R_CRCERRS; r < R_STATS_END; r += 4) (void)rr(r);   /* clear on read */

    initRings();
    hw.programRings(txRing.pa, rxRing.pa);
    enabled = true;
    writeFilters();
    wr(R_RDT, kNumRx - 1);

    linkUp = false;
    hw.setupLink(advertise, advertise1000);
}

void AnathemaGbE::stopHardware() {
    enabled = false;
    hw.disableInterrupts();
    flushDescRings();
    hw.resetMac();
    if (hw.mac != kMac82540) wr(R_CTRL_EXT, rr(R_CTRL_EXT) & ~CTRL_EXT_DRV_LOAD);
    linkUp = false;
}

/* ---- link */

void AnathemaGbE::checkLink() {
    uint32_t status = rr(R_STATUS);
    bool up = (status & STATUS_LU) != 0;
    uint32_t speed = (status & STATUS_SPEED_MASK) >= STATUS_SPEED_1000 ? 1000 :
                     (status & STATUS_SPEED_MASK) == STATUS_SPEED_100 ? 100 : 10;
    bool full = (status & STATUS_FD) != 0;
    if (up == linkUp && (!up || (speed == linkSpeed && full == linkFull))) return;
    linkUp = up;
    linkSpeed = speed;
    linkFull = full;

    if (!up) {
        if (hw.isPch()) hw.pchLinkChanged(false, 0);
        setLinkStatus(kIONetworkLinkValid);
        LOG("link down");
        return;
    }
    if (hw.isPch()) hw.pchLinkChanged(true, speed);
    const IONetworkMedium *m = speed == 1000 ? medium1000 :
                               speed == 100 ? (full ? medium100f : medium100h) : (full ? medium10f : medium10h);
    setLinkStatus(kIONetworkLinkValid | kIONetworkLinkActive, m, (uint64_t)speed * 1000000);
    LOG("link up, %u Mbit/s %s duplex", speed, full ? "full" : "half");
    if (queue) queue->service(IOBasicOutputQueue::kServiceAsync);
}

/* ---- data path */

void AnathemaGbE::reclaimTx() {
    while (txHead != txTail && (tx[txHead].status & TXS_DD)) {
        tx[txHead].status = 0;
        txHead = (txHead + 1) % kNumTx;
    }
}

/* called by the gated output queue, so it is serialised with the interrupt handler on the work loop */
UInt32 AnathemaGbE::outputPacket(mbuf_t m, void *) {
    size_t len = mbuf_pkthdr_len(m);
    if (!enabled || !linkUp || len > kMaxFrame || len == 0) {
        freePacket(m);
        if (stats) stats->outputErrors++;
        return kIOReturnOutputDropped;
    }
    if (txFree() == 0) {
        reclaimTx();
        if (txFree() == 0) return kIOReturnOutputStall;
    }
    uint32_t i = txTail;
    if (mbuf_copydata(m, 0, len, txBuf.va + i * kBufSize) != 0) {
        freePacket(m);
        if (stats) stats->outputErrors++;
        return kIOReturnOutputDropped;
    }
    freePacket(m);

    hw.queueTx(tx, txTail, txBuf.pa + i * kBufSize, (uint16_t)len);
    /*
     * The output queue gives no sign of where a run of frames ends, so the doorbell (TDT) is rung by a work-loop
     * event that runs once the caller lets go of the work loop, for all frames queued until then; every TDT write
     * is a trap to the hypervisor in a VM. A long run rings it every kTxKickEvery frames so the hardware is never idle.
     */
    if ((txTail - txKicked + kNumTx) % kNumTx >= kTxKickEvery) {
        hw.kickTx(txTail);
        txKicked = txTail;
    } else if (!kickPending) {
        kickPending = true;
        kick->interruptOccurred(NULL, NULL, 0);
    }
    if (stats) stats->outputPackets++;
    return kIOReturnOutputSuccess;
}

/* on the work loop, once whoever is handing us frames has let go of it */
void AnathemaGbE::kickTx(IOInterruptEventSource *, int) {
    kickPending = false;
    if (!enabled || txKicked == txTail) return;
    hw.kickTx(txTail);
    txKicked = txTail;
}

void AnathemaGbE::receive() {
    uint32_t done = 0, last = 0, queued = 0, bytes = 0, errs = 0;
    while (done < kNumRx && (rx[rxNext].status & RXS_DD)) {
        __sync_synchronize();
        RxDesc &d = rx[rxNext];
        uint8_t status = d.status, errors = d.errors;
        uint32_t len = d.length;
        const uint8_t *data = rxBuf.va + rxNext * kBufSize;

        bool eop = (status & RXS_EOP) != 0;
        if (rxDropping || !eop) {   /* a frame spread over several buffers is bigger than we accept */
            rxDropping = !eop;
        } else if ((errors & RXE_FRAME) || len < 14 || len > kMaxFrame) {
            errs++;
        } else {
            mbuf_t m = allocatePacket(len);
            if (m && mbuf_copyback(m, 0, len, data, MBUF_DONTWAIT) == 0) {
                /* the checksum flags are only trusted for IPv4, where they mean what IOKit expects */
                if (!(status & RXS_IXSM) && data[12] == 0x08 && data[13] == 0x00) {
                    UInt32 checked = 0, good = 0;
                    if (status & RXS_IPCS) {
                        checked |= kChecksumIP;
                        if (!(errors & RXE_IPE)) good |= kChecksumIP;
                    }
                    if (status & RXS_TCPCS) {
                        UInt32 kind = data[23] == 17 ? kChecksumUDP : kChecksumTCP;
                        checked |= kind;
                        if (!(errors & RXE_TCPE)) good |= kind;
                    }
                    if (checked) setChecksumResult(m, kChecksumFamilyTCPIP, checked, good);
                }
                netif->inputPacket(m, len, IONetworkInterface::kInputOptionQueuePacket);
                queued++;
                bytes += len;
            } else {
                if (m) freePacket(m);
                errs++;
            }
        }
        d.status = 0;
        last = rxNext;
        rxNext = (rxNext + 1) % kNumRx;
        done++;
    }
    if (done) {
        __sync_synchronize();
        wr(R_RDT, last);
    }
    if (queued) netif->flushInputQueue();
    if (stats) { stats->inputPackets += queued; stats->inputErrors += errs; }
    /* IONetworkingFamily on 27 leaves the BSD input counters at 0 (netstat -I showed no Ipkts), so feed them here;
     * output is counted by the stack itself, so nothing is added for it */
    if (queued || errs) ifnet_stat_increment_in(netif->getIfnet(), queued, bytes, errs);
}

bool AnathemaGbE::interruptFilter(IOFilterInterruptEventSource *) {
    uint32_t icr = hw.claimInterrupt(msi);
    if (!icr) return false;
    __sync_fetch_and_or(&pendingCause, icr);
    return true;
}

void AnathemaGbE::interrupt(IOInterruptEventSource *, int) {
    uint32_t cause = __sync_fetch_and_and(&pendingCause, 0);
    if (!enabled) return;
    receive();
    reclaimTx();
    if (cause & (INT_LSC | INT_RXSEQ)) checkLink();
    if (queue && txFree() > 0) queue->service(IOBasicOutputQueue::kServiceAsync);
    wr(R_IMS, INT_ENABLE_MASK);
}

/* a once-a-second backstop for link changes and anything a lost interrupt left behind */
void AnathemaGbE::tick(IOTimerEventSource *src) {
    if (!enabled) return;
    checkLink();
    receive();
    reclaimTx();
    if (queue && txFree() > 0) queue->service(IOBasicOutputQueue::kServiceAsync);
    wr(R_IMS, INT_ENABLE_MASK);
    src->setTimeoutMS(1000);
}

/* ---- IOKit glue */

bool AnathemaGbE::createWorkLoop() {
    if (!workLoop) workLoop = IOWorkLoop::workLoop();
    return workLoop != NULL;
}

IOWorkLoop *AnathemaGbE::getWorkLoop() const { return workLoop; }

IOOutputQueue *AnathemaGbE::createOutputQueue() { return IOGatedOutputQueue::withTarget(this, getWorkLoop(), 1024); }

bool AnathemaGbE::start(IOService *provider) {
    pci = OSDynamicCast(IOPCIDevice, provider);
    if (!pci) return false;
    pci->retain();   /* released in free() */
    uint16_t dev = pci->configRead16(kIOPCIConfigDeviceID);
    model = NULL;
    for (const DevId &d : kDevices)
        if (d.id == dev) { hw.mac = d.mac; model = d.name; break; }
    if (!model) return false;
    if (!super::start(provider)) return false;   /* creates the work loop and output queue */
    if (!pci->open(this)) { LOG("cannot open the PCI device"); goto fail; }

    if (pci->hasPCIPowerManagement(kPCIPMCD3Support)) pci->enablePCIPowerManagement(kPCIPMCSPowerStateD0);
    pci->setBusMasterEnable(true);
    pci->setMemoryEnable(true);
    map = pci->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress0);
    if (!map) { LOG("cannot map BAR0"); goto fail; }
    hw.regs = (volatile uint8_t *)map->getVirtualAddress();
    hw.devId = dev;
    hw.pciRev = pci->configRead8(kIOPCIConfigRevisionID);
    hw.nvmK1 = true;
    if (hw.mac == kMacSPT || hw.mac == kMacCNP) {   /* GbE flash registers inside BAR0 */
        hw.nvm.base = hw.regs + E1000_SPT_FLASH_OFFSET;
        hw.nvm.spt = true;
    } else if (hw.flashInBar1()) {                   /* ... or in BAR1 of their own */
        flashMap = pci->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress1);
        if (flashMap) hw.nvm.base = (volatile uint8_t *)flashMap->getVirtualAddress();
        else LOG("cannot map BAR1 (GbE flash registers)");
    }

    mtaRegs = hw.isPch() ? 32 : 128;
    advertise = ANAR_10HD | ANAR_10FD | ANAR_100HD | ANAR_100FD;
    advertise1000 = GTCR_1000FD;

    if (!allocDma(txRing, kRingBytes) || !allocDma(rxRing, kRingBytes) ||
        !allocDma(txBuf, kNumTx * kBufSize) || !allocDma(rxBuf, kNumRx * kBufSize)) {
        LOG("cannot allocate DMA memory");
        goto fail;
    }
    tx = (TxDesc *)txRing.va;
    rx = (RxDesc *)rxRing.va;

    hw.resetMac();
    if (!hw.readMac(macAddr.bytes)) { LOG("no valid MAC address"); goto fail; }
    hw.writeRar0(macAddr.bytes);

    {
        /*
         * Plain MSI only. The 82574 also has MSI-X, and with MSI-X enabled it reports receive and transmit as the
         * per-queue causes (RXQ0/TXQ0) routed through IVAR, which this driver does not program: received frames then
         * raised no interrupt and traffic crawled along on the one-second timer (seen with QEMU's e1000e: a 32 MB
         * download stalled at 18 MB, ping 900 ms). So ask for MSI and skip any MSI-X vector.
         */
        int index = 0, type = 0, msiIndex = -1;
        pci->configureInterrupts(kIOInterruptTypePCIMessaged, 1, 1);
        for (; pci->getInterruptType(index, &type) == kIOReturnSuccess; index++)
            if ((type & kIOInterruptTypePCIMessaged) && !(type & kIOInterruptTypePCIMessagedX)) { msiIndex = index; break; }
        msi = msiIndex >= 0;
        irq = IOFilterInterruptEventSource::filterInterruptEventSource(this,
            OSMemberFunctionCast(IOInterruptEventAction, this, &AnathemaGbE::interrupt),
            OSMemberFunctionCast(IOFilterInterruptAction, this, &AnathemaGbE::interruptFilter),
            provider, msi ? msiIndex : 0);
    }
    if (!irq || workLoop->addEventSource(irq) != kIOReturnSuccess) { LOG("cannot register the interrupt"); goto fail; }
    irq->enable();
    timer = IOTimerEventSource::timerEventSource(this,
        OSMemberFunctionCast(IOTimerEventSource::Action, this, &AnathemaGbE::tick));
    if (!timer || workLoop->addEventSource(timer) != kIOReturnSuccess) { LOG("cannot create the timer"); goto fail; }
    kick = IOInterruptEventSource::interruptEventSource(this,
        OSMemberFunctionCast(IOInterruptEventAction, this, &AnathemaGbE::kickTx));
    if (!kick || workLoop->addEventSource(kick) != kIOReturnSuccess) { LOG("cannot create the doorbell source"); goto fail; }

    {
        media = OSDictionary::withCapacity(6);
        if (!media) goto fail;
        struct { const IONetworkMedium **slot; IOMediumType type; uint64_t speed; } list[] = {
            {&mediumAuto, kIOMediumEthernetAuto, 0},
            {&medium10h, kIOMediumEthernet10BaseT | kIOMediumOptionHalfDuplex, 10000000},
            {&medium10f, kIOMediumEthernet10BaseT | kIOMediumOptionFullDuplex, 10000000},
            {&medium100h, kIOMediumEthernet100BaseTX | kIOMediumOptionHalfDuplex, 100000000},
            {&medium100f, kIOMediumEthernet100BaseTX | kIOMediumOptionFullDuplex, 100000000},
            {&medium1000, kIOMediumEthernet1000BaseT | kIOMediumOptionFullDuplex, 1000000000},
        };
        for (auto &e : list) {
            IONetworkMedium *m = IONetworkMedium::medium(e.type, e.speed);
            if (!m) goto fail;
            IONetworkMedium::addMedium(media, m);
            *e.slot = m;   /* the dictionary holds the reference */
            m->release();
        }
        if (!publishMediumDictionary(media)) { LOG("cannot publish the media"); goto fail; }
        setSelectedMedium(mediumAuto);
        setCurrentMedium(mediumAuto);
    }

    queue = getOutputQueue();
    if (!attachInterface((IONetworkInterface **)&netif, false)) { LOG("cannot attach the interface"); goto fail; }
    setLinkStatus(kIONetworkLinkValid);
    netif->registerService();
    registerService();
    LOG("%s (8086:%04x), MAC %02x:%02x:%02x:%02x:%02x:%02x, %s", model, dev, macAddr.bytes[0], macAddr.bytes[1],
        macAddr.bytes[2], macAddr.bytes[3], macAddr.bytes[4], macAddr.bytes[5], msi ? "MSI" : "legacy interrupt");
    return true;

fail:
    stop(provider);
    return false;
}

void AnathemaGbE::stop(IOService *provider) {
    if (netif) {
        detachInterface(netif, true);
        netif->release();
        netif = NULL;
    }
    if (hw.regs && enabled) stopHardware();
    if (timer) { timer->cancelTimeout(); workLoop->removeEventSource(timer); timer->release(); timer = NULL; }
    if (irq) { irq->disable(); workLoop->removeEventSource(irq); irq->release(); irq = NULL; }
    if (kick) { workLoop->removeEventSource(kick); kick->release(); kick = NULL; }
    if (pci) pci->close(this);
    super::stop(provider);
}

void AnathemaGbE::free() {
    freeDma(txRing);
    freeDma(rxRing);
    freeDma(txBuf);
    freeDma(rxBuf);
    OSSafeReleaseNULL(media);
    OSSafeReleaseNULL(flashMap);
    OSSafeReleaseNULL(map);
    OSSafeReleaseNULL(workLoop);
    OSSafeReleaseNULL(pci);
    super::free();
}

bool AnathemaGbE::configureInterface(IONetworkInterface *interface) {
    if (!super::configureInterface(interface)) return false;
    IONetworkData *data = interface->getParameter(kIONetworkStatsKey);
    if (!data || !(stats = (IONetworkStats *)data->getBuffer())) return false;
    return true;
}

IOReturn AnathemaGbE::enable(IONetworkInterface *) {
    if (enabled) return kIOReturnSuccess;
    startHardware();
    wr(R_IMS, INT_ENABLE_MASK);
    flush();
    queue->setCapacity(1024);
    queue->start();
    timer->setTimeoutMS(1000);
    checkLink();
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::disable(IONetworkInterface *) {
    if (!enabled) return kIOReturnSuccess;
    queue->stop();
    queue->flush();
    queue->setCapacity(0);
    timer->cancelTimeout();
    stopHardware();
    setLinkStatus(kIONetworkLinkValid);
    return kIOReturnSuccess;
}

/*
 * System sleep (S3) takes the chip's power. With power states registered the family calls disable() before that and
 * enable() after it, for an interface that is up, and enable() sets the whole chip up from nothing. Without them it
 * does neither: the driver would go on with a chip that has forgotten its rings.
 */
IOReturn AnathemaGbE::registerWithPolicyMaker(IOService *policyMaker) {
    static IOPMPowerState states[2] = {
        {kIOPMPowerStateVersion1, 0, 0, 0},
        {kIOPMPowerStateVersion1, kIOPMDeviceUsable, kIOPMPowerOn, kIOPMPowerOn},
    };
    return policyMaker->registerPowerDriver(this, states, 2);
}

IOReturn AnathemaGbE::setPowerState(unsigned long state, IOService *) {
    if (state && pci && asleep) {
        pci->setMemoryEnable(true);
        pci->setBusMasterEnable(true);
        LOG("awake");
    } else if (!state && !asleep) {
        LOG("going to sleep%s", enabled ? " with the interface still enabled" : "");
    }
    asleep = state == 0;
    return IOPMAckImplied;
}

IOReturn AnathemaGbE::getHardwareAddress(IOEthernetAddress *addr) {
    *addr = macAddr;
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::setHardwareAddress(const IOEthernetAddress *addr) {
    macAddr = *addr;
    hw.writeRar0(macAddr.bytes);
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::setPromiscuousMode(bool active) {
    promisc = active;
    writeFilters();
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::setMulticastMode(bool active) {
    if (!active) { bzero(mta, sizeof(mta)); allMulti = false; writeFilters(); }
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::setMulticastList(IOEthernetAddress *addrs, UInt32 count) {
    bzero(mta, sizeof(mta));
    allMulti = count > kMaxMulticast;
    /* the table is indexed by the top 10 (PCH, 32 registers) or 12 (discrete, 128) bits of the last two address bytes */
    uint32_t shift = mtaRegs == 32 ? 2 : 4;
    for (uint32_t i = 0; i < count && !allMulti; i++) {
        const uint8_t *a = addrs[i].bytes;
        uint32_t hash = ((a[4] >> (8 - shift)) | ((uint32_t)a[5] << shift)) & (mtaRegs * 32 - 1);
        mta[hash >> 5] |= 1u << (hash & 31);
    }
    writeFilters();
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::getChecksumSupport(UInt32 *mask, UInt32 family, bool isOutput) {
    if (family != kChecksumFamilyTCPIP) return kIOReturnUnsupported;
    *mask = isOutput ? 0 : (kChecksumIP | kChecksumTCP | kChecksumUDP);
    return kIOReturnSuccess;
}

IOReturn AnathemaGbE::selectMedium(const IONetworkMedium *medium) {
    if (!medium) medium = mediumAuto;
    if (medium == mediumAuto) {
        advertise = ANAR_10HD | ANAR_10FD | ANAR_100HD | ANAR_100FD;
        advertise1000 = GTCR_1000FD;
    } else {   /* a fixed choice is still negotiated, with only that mode offered */
        advertise = medium == medium10h ? ANAR_10HD : medium == medium10f ? ANAR_10FD :
                    medium == medium100h ? ANAR_100HD : medium == medium100f ? ANAR_100FD : 0;
        advertise1000 = medium == medium1000 ? GTCR_1000FD : 0;
    }
    setSelectedMedium(medium);
    if (enabled) hw.setupLink(advertise, advertise1000);
    return kIOReturnSuccess;
}

const OSString *AnathemaGbE::newVendorString() const { return OSString::withCString("Intel"); }
const OSString *AnathemaGbE::newModelString() const { return OSString::withCString(model ? model : "Ethernet"); }
