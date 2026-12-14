/*
 * Runtime control of the Ethernet-style front end through sysctl, so a network can be scanned, joined, switched
 * and left without a reboot and without a custom tool (the stock /usr/sbin/sysctl works):
 *     sysctl net.anxwifi.status                    link state, network, channel, RSSI, counters
 *     sudo sysctl -w net.anxwifi.scan=1            start a scan; read net.anxwifi.scan for the results
 *     sudo sysctl -w net.anxwifi.psk=PASS net.anxwifi.ssid=NAME     join (psk "-" for an open network)
 *     sudo sysctl -w net.anxwifi.ssid=-            leave the network and stop rejoining
 *     sudo sysctl -w net.anxwifi.power=0|1         power the card off (firmware stopped) or on (and rejoin)
 * Writes need root, unless the boot-arg anxwifi_ctl_anybody=1 lets any local user write (for images where sudo
 * cannot be used; it relaxes a permission check, so it is off by default, and the driver logs a warning when it is
 * on). The passphrase is write-only (a read says only whether one is set), applies to the next join, and is wiped
 * here once that join is accepted.
 * The oids carry CTLFLAG_ANYBODY so the handlers, not sysctl, make that decision.
 * This file is C because the sysctl declaration macros are; the controller is reached through the anx_ctl_* hooks.
 *
 * Copyright (c) 2026 the Anathema project. SPDX-License-Identifier: BSD-3-Clause
 */
#include <sys/types.h>
#include <sys/systm.h>
#include <sys/sysctl.h>
#include <sys/errno.h>
#include <sys/kauth.h>
#include <string.h>

/* implemented in AnathemaWiFi.cpp */
extern int anx_ctl_status(char *buf, size_t len);
extern int anx_ctl_scan_results(char *buf, size_t len);
extern int anx_ctl_scan_start(void);
extern int anx_ctl_join(const char *ssid, const char *psk);
extern int anx_ctl_power(int on);
extern int anx_ctl_powered(void);
extern int anx_ctl_mac(char *buf, size_t len);
extern int anx_ctl_set_mac(const char *text);

static int anx_anybody;
static char anx_psk[80];

static int anx_may_write(void)
{
	return anx_anybody || kauth_cred_issuser(kauth_cred_get());
}
static char anx_ssid[40];
static char anx_out[4096];

static int anx_sysctl_status(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	(void)oidp; (void)arg1; (void)arg2;
	anx_ctl_status(anx_out, sizeof anx_out);
	return SYSCTL_OUT(req, anx_out, strlen(anx_out) + 1);
}

static int anx_sysctl_scan(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	(void)oidp; (void)arg1; (void)arg2;
	if (req->newptr) {
		int v = 0, e;
		if (!anx_may_write())
			return EPERM;
		if (req->newlen > sizeof v)
			return EINVAL;
		if ((e = SYSCTL_IN(req, &v, req->newlen)) != 0)
			return e;
		if (anx_ctl_scan_start() != 0)
			return EBUSY;
	}
	anx_ctl_scan_results(anx_out, sizeof anx_out);
	return SYSCTL_OUT(req, anx_out, strlen(anx_out) + 1);
}

static int anx_sysctl_psk(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	(void)arg1; (void)arg2;
	if (!req->newptr)
		return SYSCTL_OUT(req, anx_psk[0] ? "(set)" : "", anx_psk[0] ? 6 : 1);
	if (!anx_may_write())
		return EPERM;
	if (req->newlen >= sizeof anx_psk)
		return EINVAL;
	char tmp[sizeof anx_psk];
	bzero(tmp, sizeof tmp);
	int e = SYSCTL_IN(req, tmp, req->newlen);
	if (e)
		return e;
	memcpy(anx_psk, tmp, sizeof anx_psk);
	bzero(tmp, sizeof tmp);
	(void)oidp;
	return 0;
}

static int anx_sysctl_ssid(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	(void)oidp; (void)arg1; (void)arg2;
	if (req->newptr) {
		if (!anx_may_write())
			return EPERM;
		if (req->newlen >= sizeof anx_ssid)
			return EINVAL;
		char tmp[sizeof anx_ssid];
		bzero(tmp, sizeof tmp);
		int e = SYSCTL_IN(req, tmp, req->newlen);
		if (e)
			return e;
		const char *psk = (anx_psk[0] && strcmp(anx_psk, "-") != 0) ? anx_psk : "";
		if (anx_ctl_join(tmp, psk) != 0)
			return EBUSY;
		/* the controller keeps its own copy for rejoining */
		bzero(anx_psk, sizeof anx_psk);
		memcpy(anx_ssid, tmp, sizeof anx_ssid);
	}
	return SYSCTL_OUT(req, anx_ssid, strlen(anx_ssid) + 1);
}

static int anx_sysctl_power(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	(void)oidp; (void)arg1; (void)arg2;
	int v = anx_ctl_powered(), e;
	if ((e = SYSCTL_OUT(req, &v, sizeof v)) != 0 || !req->newptr)
		return e;
	if (!anx_may_write())
		return EPERM;
	if ((e = SYSCTL_IN(req, &v, sizeof v)) != 0)
		return e;
	return anx_ctl_power(v != 0) == 0 ? 0 : EIO;
}

static int anx_sysctl_mac(struct sysctl_oid *oidp, void *arg1, int arg2, struct sysctl_req *req)
{
	char tmp[32];
	(void)oidp; (void)arg1; (void)arg2;
	if (req->newptr) {
		int e;
		if (!anx_may_write())
			return EPERM;
		if (req->newlen >= sizeof tmp)
			return EINVAL;
		bzero(tmp, sizeof tmp);
		if ((e = SYSCTL_IN(req, tmp, req->newlen)) != 0)
			return e;
		if ((e = anx_ctl_set_mac(tmp)) != 0)
			return e;
	}
	anx_ctl_mac(tmp, sizeof tmp);
	return SYSCTL_OUT(req, tmp, strlen(tmp) + 1);
}

SYSCTL_DECL(_net);
SYSCTL_NODE(_net, OID_AUTO, anxwifi, CTLFLAG_RW | CTLFLAG_LOCKED, 0, "Anathema Wi-Fi");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, status, CTLTYPE_STRING | CTLFLAG_RD | CTLFLAG_LOCKED, 0, 0, anx_sysctl_status,
    "A", "link status");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, scan, CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_ANYBODY | CTLFLAG_LOCKED, 0, 0, anx_sysctl_scan,
    "A", "write 1 to scan; read the results");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, psk, CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_ANYBODY | CTLFLAG_LOCKED, 0, 0, anx_sysctl_psk,
    "A", "passphrase for the next join (\"-\": open)");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, power, CTLTYPE_INT | CTLFLAG_RW | CTLFLAG_ANYBODY | CTLFLAG_LOCKED, 0, 0,
    anx_sysctl_power, "I", "card powered (write 0 or 1)");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, mac, CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_ANYBODY | CTLFLAG_LOCKED, 0, 0, anx_sysctl_mac,
    "A", "station address (write xx:xx:xx:xx:xx:xx, \"random\" or \"perm\" while not joined)");
SYSCTL_PROC(_net_anxwifi, OID_AUTO, ssid, CTLTYPE_STRING | CTLFLAG_RW | CTLFLAG_ANYBODY | CTLFLAG_LOCKED, 0, 0, anx_sysctl_ssid,
    "A", "network to join (\"-\": leave)");

void anx_sysctl_register(const char *ssid, int anybody)
{
	anx_anybody = anybody;
	if (ssid)
		strlcpy(anx_ssid, ssid, sizeof anx_ssid);
	sysctl_register_oid(&sysctl__net_anxwifi);
	sysctl_register_oid(&sysctl__net_anxwifi_status);
	sysctl_register_oid(&sysctl__net_anxwifi_scan);
	sysctl_register_oid(&sysctl__net_anxwifi_psk);
	sysctl_register_oid(&sysctl__net_anxwifi_ssid);
	sysctl_register_oid(&sysctl__net_anxwifi_power);
	sysctl_register_oid(&sysctl__net_anxwifi_mac);
}

void anx_sysctl_unregister(void)
{
	sysctl_unregister_oid(&sysctl__net_anxwifi_mac);
	sysctl_unregister_oid(&sysctl__net_anxwifi_power);
	sysctl_unregister_oid(&sysctl__net_anxwifi_ssid);
	sysctl_unregister_oid(&sysctl__net_anxwifi_psk);
	sysctl_unregister_oid(&sysctl__net_anxwifi_scan);
	sysctl_unregister_oid(&sysctl__net_anxwifi_status);
	sysctl_unregister_oid(&sysctl__net_anxwifi);
	bzero(anx_psk, sizeof anx_psk);
}
