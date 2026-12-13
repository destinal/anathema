# AnathemaWiFi

Intel Wi-Fi 6 AX200 driver: the chip backend (`src/iwl`, `src/wpa`, `src/crypto`, interface in
`include/wifi_backend.h`) and an Ethernet front end (`AnathemaWiFi.cpp`, `anx_sysctl.c`). The native macOS Wi-Fi
front end on the same backend is `../AnxWiFi80211`; its [README](../AnxWiFi80211/README.md) covers both drivers:
building, firmware, what was tested (QEMU only, emulated card) and the limits. Licences: THIRD_PARTY.md.
