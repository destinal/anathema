################################################################################
#
# anathema-usbmuxd
#
################################################################################

ANATHEMA_USBMUXD_VERSION = 78a75a31a6c016782a7aeb82cc14b331a7adbc83
ANATHEMA_USBMUXD_SOURCE = usbmuxd-78a75a31a6c016782a7aeb82cc14b331a7adbc83.tar.gz
ANATHEMA_USBMUXD_SITE = https://github.com/libimobiledevice/usbmuxd/archive/78a75a31a6c016782a7aeb82cc14b331a7adbc83
ANATHEMA_USBMUXD_LICENSE = GPL-2.0 or GPL-3.0
ANATHEMA_USBMUXD_LICENSE_FILES = COPYING.GPLv2 COPYING.GPLv3
ANATHEMA_USBMUXD_DEPENDENCIES = host-pkgconf libplist libusb anathema-libimobiledevice-glue anathema-libimobiledevice
ANATHEMA_USBMUXD_AUTORECONF = YES
# no systemd and no udev in this image: /etc/anathema/rc starts the daemon when an Apple device appears
ANATHEMA_USBMUXD_CONF_OPTS = --without-systemd --with-udevrulesdir=/usr/lib/udev/rules.d

# a source archive of one commit has no git history to take its version from
define ANATHEMA_USBMUXD_SAY_VERSION
	echo 1.1.2-git-78a75a31 > $(@D)/.tarball-version
endef
ANATHEMA_USBMUXD_POST_PATCH_HOOKS += ANATHEMA_USBMUXD_SAY_VERSION

$(eval $(autotools-package))
