################################################################################
#
# anathema-libusbmuxd
#
################################################################################

ANATHEMA_LIBUSBMUXD_VERSION = 2.1.1
ANATHEMA_LIBUSBMUXD_SOURCE = libusbmuxd-2.1.1.tar.bz2
ANATHEMA_LIBUSBMUXD_SITE = https://github.com/libimobiledevice/libusbmuxd/releases/download/2.1.1
ANATHEMA_LIBUSBMUXD_LICENSE = LGPL-2.1+
ANATHEMA_LIBUSBMUXD_LICENSE_FILES = COPYING
ANATHEMA_LIBUSBMUXD_DEPENDENCIES = host-pkgconf libplist anathema-libimobiledevice-glue
ANATHEMA_LIBUSBMUXD_INSTALL_STAGING = YES

$(eval $(autotools-package))
