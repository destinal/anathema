################################################################################
#
# anathema-b43-fwcutter: Buildroot's b43-fwcutter, for the target
#
################################################################################

ANATHEMA_B43_FWCUTTER_VERSION = 019
ANATHEMA_B43_FWCUTTER_SITE = http://bues.ch/b43/fwcutter
ANATHEMA_B43_FWCUTTER_SOURCE = b43-fwcutter-$(ANATHEMA_B43_FWCUTTER_VERSION).tar.bz2
ANATHEMA_B43_FWCUTTER_LICENSE = BSD-2-Clause
ANATHEMA_B43_FWCUTTER_LICENSE_FILES = COPYING

define ANATHEMA_B43_FWCUTTER_BUILD_CMDS
	$(MAKE) -C $(@D) $(TARGET_CONFIGURE_OPTS)
endef

define ANATHEMA_B43_FWCUTTER_INSTALL_TARGET_CMDS
	$(INSTALL) -D -m 0755 $(@D)/b43-fwcutter $(TARGET_DIR)/usr/bin/b43-fwcutter
endef

$(eval $(generic-package))
