################################################################################
#
# anathema-libtatsu
#
################################################################################

ANATHEMA_LIBTATSU_VERSION = 1.0.5
ANATHEMA_LIBTATSU_SOURCE = libtatsu-1.0.5.tar.bz2
ANATHEMA_LIBTATSU_SITE = https://github.com/libimobiledevice/libtatsu/releases/download/1.0.5
ANATHEMA_LIBTATSU_LICENSE = LGPL-2.1+
ANATHEMA_LIBTATSU_LICENSE_FILES = COPYING
ANATHEMA_LIBTATSU_DEPENDENCIES = host-pkgconf libplist libcurl
ANATHEMA_LIBTATSU_INSTALL_STAGING = YES

$(eval $(autotools-package))
