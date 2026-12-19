################################################################################
#
# anathema-libimobiledevice-glue
#
################################################################################

ANATHEMA_LIBIMOBILEDEVICE_GLUE_VERSION = 1.3.2
ANATHEMA_LIBIMOBILEDEVICE_GLUE_SOURCE = libimobiledevice-glue-1.3.2.tar.bz2
ANATHEMA_LIBIMOBILEDEVICE_GLUE_SITE = https://github.com/libimobiledevice/libimobiledevice-glue/releases/download/1.3.2
ANATHEMA_LIBIMOBILEDEVICE_GLUE_LICENSE = LGPL-2.1+
ANATHEMA_LIBIMOBILEDEVICE_GLUE_LICENSE_FILES = COPYING
ANATHEMA_LIBIMOBILEDEVICE_GLUE_DEPENDENCIES = host-pkgconf libplist
ANATHEMA_LIBIMOBILEDEVICE_GLUE_INSTALL_STAGING = YES

$(eval $(autotools-package))
