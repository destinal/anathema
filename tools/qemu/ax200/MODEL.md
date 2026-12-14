# The AX200 model: what it does and where it stands

The device (`hw/net/iwl-ax200.c` and `iwl-ax200.h`, which `patches/0001-hw-net-intel-ax200-model.patch` adds to
QEMU) is an Intel Wi-Fi 6 AX200 (PCI 8086:2723) as the driver sees it: PCIe registers, the context-info boot, the
RX and TX rings in host memory, host commands and notifications. It is not a radio and does not run Intel's
firmware. It answers the way the firmware does, and the "air" is a pair of simulated access points
(`hw/net/anx_wifi_ap.c`, same patch):

| name             | security              | channel | BSSID             |
|------------------|-----------------------|---------|-------------------|
| `anathema-open` | open                  | 6       | 02:61:6e:61:74:02 |
| `anathema`      | WPA2-PSK, CCMP        | 11      | 02:61:6e:61:74:03 |

The password for `anathema` is `anathema`. The network behind both access points is the QEMU netdev given to the
device (`-netdev user,id=wan -device iwl-ax200,netdev=wan`).

The layouts follow what Linux 7.3.8's iwlwifi/iwlmvm reads and writes for `iwlwifi-cc-a0-77.ucode`. Struct versions
come from that file's command-version TLV (read with a small script of ours that is not in this repository). The
driver is used only as a reference for behaviour and layouts. No code was taken from it.

## Stages

All of these were checked by booting a Linux guest (Linux 7.3.8 iwlwifi, `wpa_supplicant`) on the model. **The
guest image, the script that ran it and the logs of those runs are not in this repository**, so the results here
cannot be reproduced from this tree alone: they record what was run and seen at the time. "Seen" means the lines
quoted were in the guest console. The last column is the name the run had in that script, kept as a label for the
proof section below.

| # | stage | status | run |
|---|-------|--------|------|
| 1 | probe: registers, NIC handshake, MSI-X | works | `probe` |
| 2 | context-info boot, ALIVE v6 | works | `probe` |
| 3 | commands, NVM, INIT_COMPLETE; `wlan0` comes up | works | `up` |
| 4 | UMAC scan, beacons as RX MPDUs | works | `scan` |
| 5 | data queues, TX path, TX responses, session protection; association with `anathema-open` | works | `connect-open` |
| 6 | WPA2 with `wpa_supplicant`, keys in the "firmware" (hardware crypto, not `swcrypto`) | works | `connect-wpa` |
| 7 | data: DHCP, ping, UDP, TCP over both networks | works | `ping-open`, `ping-wpa` |

### 1-4 (earlier work)

* Identity: hw_rev 0x340, rf_id 0x10a100. The driver prints "Detected Intel(R) Wi-Fi 6 AX200 160MHz".
* MSI-X has 16 vectors: the table is at BAR0+0x2000, the PBA at +0x3000, and causes, masks and IVAR are at 0x2800+.
  MSI and INTx (and so the ICT) are not modelled.
* Context info (`CSR_CTXT_INFO_BA`) gives RX queue 0 and the command queue. ALIVE v6 carries the error-table
  addresses from the firmware file's TLVs. These are properties (`lmac-err-table`, `umac-err-table`), since another
  firmware file has other addresses.
* NVM_GET_INFO v4 has no LAR and the 51-channel extended list. The MAC address comes from CSR 0x380 (the `mac`
  property).
* SCAN_REQ_UMAC v15: each access point on a requested channel answers with its beacon, then SCAN_COMPLETE_UMAC.

### 5: TX path and association

* **SCD_QUEUE_CONFIG_CMD (05.17) v3**: ADD hands out queue numbers from 1 (0 is the command queue), with
  size = 1 << (cb_size + 3). It answers with the 8-byte `iwl_tx_queue_cfg_rsp`. REMOVE and MODIFY find the queue
  by station mask and TID.
* **Frames on data queues**: the TBs hold the 4-byte command header, then the 20-byte TX command (22000 layout,
  TX_CMD v7-9), then the MAC header, 2 bytes of padding if `offload_assist` says PAD, then the payload. The header
  length comes from `offload_assist` (MH_SIZE, in 16-bit words).
* The firmware's jobs that the model takes on:
  * It numbers QoS data frames (per queue).
  * It adds the CCMP header on frames not marked ENCRYPT_DIS (stage 6).
  * It fills in the TCP/UDP checksum when `offload_assist` has L4_EN (stage 7).
* **TX response**: TX_CMD (00.1c) notification v7, one frame, 48 bytes.
  * The trailing SCD SSN is the TFD index after the frame, so the driver reclaims it.
  * `ra_tid` comes from the queue's station mask and TID.
  * Frames to a known access point or to a group address are acknowledged (status SUCCESS). Others fail with
    LONG_LIMIT, as if nobody answered.
* **The access point side**:
  * Authentication: open system only. Other algorithms get status 13.
  * Association answers with a response. About 20 ms later the access point starts the 4-way handshake on a
    protected network.
  * Probe requests are answered.
  * Deauthentication and disassociation end the link.
  * While the client is with an access point, that access point's beacon is delivered every 102.4 ms. mac80211
    takes the DTIM period from it.
* **SESSION_PROTECTION_CMD (03.05)**: the start notification (03.fb v2) goes out at once. The end notification
  follows after `duration_tu`. REMOVE cancels it without a notification, because the driver has already forgotten
  the session.
* **TXPATH_FLUSH (01.1e) v2**: answered with the station's queues and their read pointers. Nothing is ever left to
  flush, because every frame is answered when it is queued. Without this answer the driver warns
  (`iwl_mvm_flush_sta_tids`) on disconnect.
* **STATISTICS_CMD (01.9c)**: an empty reply, then STATISTICS_NOTIFICATION v15 (480 bytes, operational). Without
  it the driver waits 200 ms on every association.

### 6: WPA2 with hardware crypto

* The EAPOL handshake runs between `wpa_supplicant` and the access point simulator over unprotected data frames.
* **SEC_KEY_CMD (05.18) v1**: ADD, MODIFY and REMOVE are tracked. The pairwise key is id 0. The group key is id 1
  with the MCAST flag.
* **TX**: on a data frame without ENCRYPT_DIS, the model takes the station's pairwise key and inserts the CCMP
  header with the key's next PN (starting from `tx_seq`). The model does not run AES. The payload stays in clear
  "on the air", and the access point side accepts it only if the key the driver installed is the agreed TK.
* **RX**: the access point sends protected frames with the PTK (unicast) or the GTK (group, key 1). The model
  checks that the driver installed the matching key, then hands the frame up as a chip that decrypts does:
  * the CCMP header is kept and the MIC is stripped;
  * the status has SEC_CCM, DECRYPTED and MIC_OK;
  * mac80211 checks the PN.

  A missing or wrong key drops the frame, as a MIC failure would.

### 7: data

* Packets from the netdev for the client's address or a group address are sent as data frames from the access
  point. They are protected on `anathema`. Packets from the client go out on the netdev once the port is open
  (open network: after association; WPA2: after the 4-way handshake).
* The test guest's network was slirp (`-netdev user`):
  * DHCP hands out 10.0.2.15;
  * 10.0.2.2 answers ping and TFTP;
  * a `guestfwd` at 10.0.2.100:80 answers HTTP.

  The UDP and TCP tests matter because the kernel leaves their checksums to the card.

## Proof (what was run, what was seen)

Every run had a 60-second limit and the model's debug output on (the device's `debug` property, which is where
the "model log" lines below come from), and showed no `WARNING`, `Call Trace` or `BUG:` in the guest console. The
lines below were copied from those consoles; the full logs were not kept in this repository.

* `connect-open`:
  ```
  wlan0: authenticated
  wlan0: RX AssocResp from 02:61:6e:61:74:02 (capab=0x401 status=0 aid=1)
  wlan0: associated
  Connected to 02:61:6e:61:74:02 (on wlan0)  SSID: anathema-open  freq: 2437.0
  ```
* `connect-wpa`:
  ```
  wlan0: WPA: RX message 1 of 4-Way Handshake from 02:61:6e:61:74:03 (ver=2)
  wlan0: WPA: Installing PTK to the driver
  wlan0: WPA: Installing GTK to the driver (keyidx=1 tx=0 len=16)
  wlan0: WPA: Key negotiation completed with 02:61:6e:61:74:03 [PTK=CCMP GTK=CCMP]
  wpa_state=COMPLETED
  ```
  The model log shows `key 0 (pairwise, flags 0x2)`, `key 1 (group, flags 0x42)` and data frames `fc 0x4108`
  (protected) after them.
* `ping-open` and `ping-wpa`:
  ```
  udhcpc: lease of 10.0.2.15 obtained from 10.0.2.2, lease time 86400
  3 packets transmitted, 3 packets received, 0% packet loss
  hello over udp
  hello over tcp
  ```
  On `ping-wpa` the model log shows packets "encrypted by the firmware" going out and 18 packets "decrypted with
  the installed key" coming in, with none dropped.

## What is faked or simplified

* **No radio**:
  * Every frame "goes out" at once and is acknowledged at once, with no retries.
  * The reported rate is always 1 Mb/s CCK on 2.4 GHz (6 Mb/s OFDM on 5 GHz).
  * The signal is fixed per access point.
  * The access points are 802.11b/g only: no HT/VHT/HE and no WMM. So there are no QoS data frames, no
    aggregation and no block-ack sessions.
* **Scan**: after about 20 ms, each access point on a requested channel answers with its beacon. The model does
  not send probe requests during the scan.
* **Beacons**: only the access point the client is with sends them, every one passed up. REPLY_BEACON_FILTERING_CMD
  is accepted but not applied. There is no missed-beacon notification.
* **Crypto**: CCMP only, and no AES runs in the model. The check is that the key the driver installed equals the
  key the access point agreed, which is what a real MIC check would catch.
* **No RX checksum offload**: `l3l4_flags` is 0, so the stack verifies RX checksums itself.
* **One client link at a time**. The station ID is taken from the queue's station mask. STA_CONFIG_CMD, MAC_CONFIG_CMD
  and LINK_CONFIG_CMD are not parsed.
* **Commands answered with a bare status 0** (accepted, nothing else). The driver needs nothing more from them in
  these tests: ECHO, PHY_CONTEXT, SCAN_CFG, LEDS, BT_COEX_CI, TX_ANT_CONFIGURATION, BT_CONFIG, REDUCE_TX_POWER,
  MAC_PM_POWER_TABLE, POWER_TABLE, RSS_CONFIG, MCAST_FILTER, REPLY_SF_CFG, REPLY_BEACON_FILTERING, LDBG_CONFIG,
  SHARED_MEM_CFG, SOC_CONFIGURATION, INIT_EXTENDED_CFG, SYSTEM_STATISTICS, MAC_CONFIG, LINK_CONFIG, STA_CONFIG,
  TEMP_REPORTING_THRESHOLDS, RLC_CONFIG, RFH_QUEUE_CONFIG, TLC_MNG_CONFIG, 0c.01 (MCC), DBGC_SUSPEND_RESUME.
* **Not modelled**:
  * power save;
  * D3/WoWLAN;
  * RF-kill changes;
  * firmware error dumps;
  * MCC/LAR (the driver notes "Conflict between TLV & NVM regarding enabling LAR" and goes on);
  * temperature/CT-kill;
  * an access point that deauthenticates the client on its own.
* **Switching access points off** (a test aid for link-loss handling): the `aps-off` property is a bitmask, settable
  at run time (`qom-set /machine/peripheral/ID aps-off MASK` on the monitor or QMP; bit 0 is anathema-open, bit 1 is
  anathema). While an access point's bit is set, it sends nothing (no beacons, scan answers, responses or data) and
  acknowledges nothing, as if it had gone out of range. Clearing the bit brings it back. Default 0. The Linux tests
  above were re-run with this in the model, and all seven pass.
* **Firmware crash** (a test aid for recovery): `qom-set /machine/peripheral/ID fw-crash on` makes running firmware
  "assert". It stops as after a reset, so nothing more is answered, and the SW_ERR interrupt cause (bit 25) is
  raised. The driver has to reset the device and load the firmware again. The LMAC and UMAC error logs at the
  addresses ALIVE gave are filled in: valid 1, error_id 0x35 (SYSASSERT; 0x20000035 for UMAC), data1 0x4d4f444c
  ("MODL"), the rest 0. Linux's iwlwifi dumps them as `0x00000035 | SYSASSERT`.
* **Group key rekey** (a test aid): `qom-set /machine/peripheral/ID gtk-rekey on` makes the associated WPA2 access
  point start a group key handshake (802.11-2016 12.7.7). Message 1 goes protected with the PTK and carries a new
  GTK under the other key number (1 then 2). Once the client's message 2 passes its MIC, group frames use the new
  key, and the model logs which key decrypted each group packet. Linux 7.3.8 iwlwifi with wpa_supplicant
  completes it and goes on with key 2.
* **Pairwise rekey** (a test aid): `qom-set /machine/peripheral/ID ptk-rekey on`. On an associated WPA2 link the
  AP starts a new 4-way handshake: a new ANonce, and messages 1 and 3 protected under the current key. Data keeps
  the old pairwise key until the client's message 4, then the AP switches to the new key and restarts its packet
  numbers. The model logs `ap: pairwise rekey started` and `new pairwise key in use`. If message 2 fails its MIC,
  the link stays on the old key.
* **TX hold** (a test aid): `qom-set /machine/peripheral/ID tx-hold on|off`. While on, the data queues are not
  served: no frames go out and no TX responses come back, so the driver's TX ring fills as on a congested
  channel. The command queue keeps working. Off sends everything that waited.
* `roam-ap` (device property, default off): a third access point, a second BSS of "anathema" (WPA2, same
  password) on channel 1 at -60 dBm, BSSID 02:61:6e:61:74:04, `aps-off` bit 2. It exists for roaming
  tests; without the property the world is the usual two networks. A switched-off access point no longer answers
  probe requests either. A client whose access point went off may authenticate with another one; before this
  change the model ignored all of the client's frames until its old access point came back.
* `hidden-ap` (device property, default off): a fifth access point, "anathema-hidden". It is open, on channel 6 at
  -45 dBm, BSSID 02:61:6e:61:74:06, and is `aps-off` bit 4. Its beacons carry an empty SSID. A probe request sent
  by the driver is answered only when it names the network. In a firmware scan it is answered by name (a probe
  response) only when the scan's `direct_scan[0]` is its SSID and that channel's flags have bit 0 set. That bit is
  the SSID bitmap iwlmvm sets; without it real firmware sends no directed probe. Linux's wildcard scan shows it
  without a name.
* `ap5` (device property, default off): a fourth access point, "anathema-5g". It is open, on channel 36 (5180 MHz)
  at -52 dBm, BSSID 02:61:6e:61:74:05, with OFDM-only rates (6/12/24 basic), and is `aps-off` bit 3. Linux's scan
  shows it at 5180 MHz.
* `lar` (device property, default off): the NVM says LAR is on, as on most real cards. MCC_UPDATE_CMD then answers
  with an iwl_mcc_update_resp_v4: "ZZ", status 0, and the NVM's 51 channel flags. Linux 7.3.8 does its LAR
  set-up with it and passes ping-wpa. Without it, MCC_UPDATE gets a bare status as before.
* `eapol-delay` (device property, ms, default 20) sets how soon after its association response the access point
  sends message 1 of the 4-way handshake. With 0, message 1 races the driver's post-association commands, as with
  a real AP that answers at once. Linux passes with 0 too.
* An authentication from a new station address to the current access point (a driver that changed its MAC
  address) starts a fresh link.

## Open ends

* The access points are 802.11g, so the HT/VHT/HE paths are untested: rate scaling notifications (TLC), block-ack
  (BA_NOTIF, RX BAID allocation), A-MSDU and QoS data from the AP. Testing them would need an HT/HE access point
  in the simulator and the matching notifications in the model.
* The 5 GHz channels are in the NVM list but no access point is on them.
* Disconnect and reconnect were seen once (in a run where the handshake timed out, wpa_supplicant deauthenticated,
  then authenticated and associated again, with no warnings), but there is no test for them yet.
