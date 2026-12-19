################################################################################
#
# anathema-libimobiledevice
#
################################################################################

ANATHEMA_LIBIMOBILEDEVICE_VERSION = 1.4.0
ANATHEMA_LIBIMOBILEDEVICE_SOURCE = libimobiledevice-1.4.0.tar.bz2
ANATHEMA_LIBIMOBILEDEVICE_SITE = https://github.com/libimobiledevice/libimobiledevice/releases/download/1.4.0
ANATHEMA_LIBIMOBILEDEVICE_LICENSE = LGPL-2.1+ (library), GPL-2.0+ (tools)
ANATHEMA_LIBIMOBILEDEVICE_LICENSE_FILES = COPYING.LESSER COPYING
ANATHEMA_LIBIMOBILEDEVICE_DEPENDENCIES = host-pkgconf libplist openssl anathema-libimobiledevice-glue anathema-libusbmuxd anathema-libtatsu
ANATHEMA_LIBIMOBILEDEVICE_INSTALL_STAGING = YES
ANATHEMA_LIBIMOBILEDEVICE_CONF_OPTS = --without-cython --without-readline

$(eval $(autotools-package))
