#!/bin/bash
# Fetch NVIDIA's signed GM20x firmware that nvkm's acr (gm200) and gr (gm200) request, from linux-firmware at a pinned
# commit, file by file (no clone), and check every file against the SHA-256 written here. Refuses on any mismatch.
#
#   tools/fetch-firmware.sh OUTDIR     -> OUTDIR/nvidia/gm20{0,4,6}/{acr,gr}/*.bin, OUTDIR/LICENCE.nvidia
#
# The files are NVIDIA's, under LICENCE.nvidia (redistributable, binary only, unmodified, with the licence; see
# THIRD_PARTY.md at the repository root). They go into the build output only and are never committed.
#
# The list is what nvkm asks for (subdev/acr/gm200.c: acr/bl, acr/ucode_load, acr/ucode_unload; engine/gr/gm200.c and
# gk20a.c: gr/{fecs,gpccs}_{bl,inst,data,sig}, gr/sw_{ctx,nonctx,bundle_init,method_init}; core/firmware.c makes the
# path nvidia/<chip>/<name>.bin), for GM200, GM204 and GM206. linux-firmware stores some GM204/GM206 files as links to
# GM200's (its WHENCE "Link:" lines); those are fetched once under their GM200 name and written under both.
# SPDX-License-Identifier: MIT
set -euo pipefail
[ $# -eq 1 ] || { echo "usage: $0 OUTDIR" >&2; exit 2; }

# linux-firmware tag 20261124
COMMIT=c46910a4cbd8332ac45205424c5383dfbcb99ac5
MIRRORS=(
	"https://git.kernel.org/pub/scm/linux/kernel/git/firmware/linux-firmware.git/plain/%s?id=$COMMIT"
	"https://gitlab.com/kernel-firmware/linux-firmware/-/raw/$COMMIT/%s"
)

# name served to nvkm | file in linux-firmware at COMMIT | size | SHA-256
FILES="
nvidia/gm200/acr/bl.bin             nvidia/gm200/acr/bl.bin             832   5b6abc625aefb3cd2a8617d87f1a8308e98fcfc1dfffe0857d77a5185dd45965
nvidia/gm200/acr/ucode_load.bin     nvidia/gm200/acr/ucode_load.bin     10144 c8259b7db94acf8c01df1a282fd73d9bdfadce70ae9e27c9b17d5d1ddb901a64
nvidia/gm200/acr/ucode_unload.bin   nvidia/gm200/acr/ucode_unload.bin   1440  5109fe637e33e8c6d76a5f4bf93ef4f73e7ea5ba942ee15a934773b8d073576f
nvidia/gm200/gr/fecs_bl.bin         nvidia/gm200/gr/fecs_bl.bin         576   58a14906a9ad69a141ea417481a9464928aa0e56cff98a35753d712a91029ac7
nvidia/gm200/gr/fecs_data.bin       nvidia/gm200/gr/fecs_data.bin       1968  f0119aa688bff0a64334e34d015bea9ddd3a5a5cabd6877c9596ef74dd15d777
nvidia/gm200/gr/fecs_inst.bin       nvidia/gm200/gr/fecs_inst.bin       16271 674bdbcf56f011820838ff334688fb8a027aef6ca18371ac382d205491954ef8
nvidia/gm200/gr/fecs_sig.bin        nvidia/gm200/gr/fecs_sig.bin        76    fbb04dc17a67cfaee440130105fcabd3983e3f8562e8064155577f36d22c325b
nvidia/gm200/gr/gpccs_bl.bin        nvidia/gm200/gr/gpccs_bl.bin        576   af1d42219e8184c10ab89fcd93607b36b2240c9c56e239ec797946890c8064c2
nvidia/gm200/gr/gpccs_data.bin      nvidia/gm200/gr/gpccs_data.bin      2056  08fa664897c6615f504905613b4797d3a22372ce668587cdccbb7ee947c6a64b
nvidia/gm200/gr/gpccs_inst.bin      nvidia/gm200/gr/gpccs_inst.bin      9768  2dc59a73d9e5551c69b9c1e6e305de3e6fc701f2d9b92a710be416a54da591b7
nvidia/gm200/gr/gpccs_sig.bin       nvidia/gm200/gr/gpccs_sig.bin       76    5565560b0729dd3b4af0dbd03b85394ae2836e91fc87120deed278e49e4cb572
nvidia/gm200/gr/sw_bundle_init.bin  nvidia/gm200/gr/sw_bundle_init.bin  7616  b5732f4e412384f411d3d7e5ec1fcbcc95b93b68957cecf6e351bb6a62675df0
nvidia/gm200/gr/sw_ctx.bin          nvidia/gm200/gr/sw_ctx.bin          5592  bf11e39dfc6b516319bf8834ae74619b89f86993b629b32e372f2d37101fa3a1
nvidia/gm200/gr/sw_method_init.bin  nvidia/gm200/gr/sw_method_init.bin  10800 6372e2f6f547d7bd086beb066ce46ac379795f95c38eeeedd9e13c7b32515b24
nvidia/gm200/gr/sw_nonctx.bin       nvidia/gm200/gr/sw_nonctx.bin       1440  bd9bd74512a6e4e6c255575c059b85e09635f6a4e9033458d5515899fb63b277
nvidia/gm204/acr/bl.bin             nvidia/gm200/acr/bl.bin             832   5b6abc625aefb3cd2a8617d87f1a8308e98fcfc1dfffe0857d77a5185dd45965
nvidia/gm204/acr/ucode_load.bin     nvidia/gm200/acr/ucode_load.bin     10144 c8259b7db94acf8c01df1a282fd73d9bdfadce70ae9e27c9b17d5d1ddb901a64
nvidia/gm204/acr/ucode_unload.bin   nvidia/gm200/acr/ucode_unload.bin   1440  5109fe637e33e8c6d76a5f4bf93ef4f73e7ea5ba942ee15a934773b8d073576f
nvidia/gm204/gr/fecs_bl.bin         nvidia/gm200/gr/fecs_bl.bin         576   58a14906a9ad69a141ea417481a9464928aa0e56cff98a35753d712a91029ac7
nvidia/gm204/gr/fecs_data.bin       nvidia/gm204/gr/fecs_data.bin       1968  b5794424052f550b701f583c5ac346989eb08359fc17d27169f58203122f44ce
nvidia/gm204/gr/fecs_inst.bin       nvidia/gm200/gr/fecs_inst.bin       16271 674bdbcf56f011820838ff334688fb8a027aef6ca18371ac382d205491954ef8
nvidia/gm204/gr/fecs_sig.bin        nvidia/gm204/gr/fecs_sig.bin        76    1a0b352932e485f6feff6b78a2bda44a35e13163c260d1ac52f74ec427cd294b
nvidia/gm204/gr/gpccs_bl.bin        nvidia/gm200/gr/gpccs_bl.bin        576   af1d42219e8184c10ab89fcd93607b36b2240c9c56e239ec797946890c8064c2
nvidia/gm204/gr/gpccs_data.bin      nvidia/gm204/gr/gpccs_data.bin      2056  33f944b5f2d190ea86f9974fd248328608bb12e981c5844ea909c4cfecbea954
nvidia/gm204/gr/gpccs_inst.bin      nvidia/gm200/gr/gpccs_inst.bin      9768  2dc59a73d9e5551c69b9c1e6e305de3e6fc701f2d9b92a710be416a54da591b7
nvidia/gm204/gr/gpccs_sig.bin       nvidia/gm204/gr/gpccs_sig.bin       76    4317101b143f147d431b5267039dd47b72523db21d35d699cc32810e5b156fae
nvidia/gm204/gr/sw_bundle_init.bin  nvidia/gm200/gr/sw_bundle_init.bin  7616  b5732f4e412384f411d3d7e5ec1fcbcc95b93b68957cecf6e351bb6a62675df0
nvidia/gm204/gr/sw_ctx.bin          nvidia/gm200/gr/sw_ctx.bin          5592  bf11e39dfc6b516319bf8834ae74619b89f86993b629b32e372f2d37101fa3a1
nvidia/gm204/gr/sw_method_init.bin  nvidia/gm200/gr/sw_method_init.bin  10800 6372e2f6f547d7bd086beb066ce46ac379795f95c38eeeedd9e13c7b32515b24
nvidia/gm204/gr/sw_nonctx.bin       nvidia/gm200/gr/sw_nonctx.bin       1440  bd9bd74512a6e4e6c255575c059b85e09635f6a4e9033458d5515899fb63b277
nvidia/gm206/acr/bl.bin             nvidia/gm200/acr/bl.bin             832   5b6abc625aefb3cd2a8617d87f1a8308e98fcfc1dfffe0857d77a5185dd45965
nvidia/gm206/acr/ucode_load.bin     nvidia/gm206/acr/ucode_load.bin     10144 2621ad9ea92995814e0327365b3ffeb367433da4c9b1fc0c4c14f93e58915792
nvidia/gm206/acr/ucode_unload.bin   nvidia/gm206/acr/ucode_unload.bin   1440  e716e6479860a94e746420b26c26eb7486c87898d36a1c882211191e116315a7
nvidia/gm206/gr/fecs_bl.bin         nvidia/gm200/gr/fecs_bl.bin         576   58a14906a9ad69a141ea417481a9464928aa0e56cff98a35753d712a91029ac7
nvidia/gm206/gr/fecs_data.bin       nvidia/gm206/gr/fecs_data.bin       1968  47d32161bd243261be59a7ebbe184681f6d0f7d43b62fba60559d90dc83c4061
nvidia/gm206/gr/fecs_inst.bin       nvidia/gm200/gr/fecs_inst.bin       16271 674bdbcf56f011820838ff334688fb8a027aef6ca18371ac382d205491954ef8
nvidia/gm206/gr/fecs_sig.bin        nvidia/gm206/gr/fecs_sig.bin        76    2845a954e261632b1b1593263e7ce44ed3bd3404dbe12a6043dec8930135c28f
nvidia/gm206/gr/gpccs_bl.bin        nvidia/gm200/gr/gpccs_bl.bin        576   af1d42219e8184c10ab89fcd93607b36b2240c9c56e239ec797946890c8064c2
nvidia/gm206/gr/gpccs_data.bin      nvidia/gm206/gr/gpccs_data.bin      2056  e665c3469164e179ea791bfb5e25261830054ccd12616481b627e731045088ca
nvidia/gm206/gr/gpccs_inst.bin      nvidia/gm200/gr/gpccs_inst.bin      9768  2dc59a73d9e5551c69b9c1e6e305de3e6fc701f2d9b92a710be416a54da591b7
nvidia/gm206/gr/gpccs_sig.bin       nvidia/gm206/gr/gpccs_sig.bin       76    07f6fe18cf0313ec6064e3f1712fc180a208c5f1712fc754c9b5635340aee9f2
nvidia/gm206/gr/sw_bundle_init.bin  nvidia/gm200/gr/sw_bundle_init.bin  7616  b5732f4e412384f411d3d7e5ec1fcbcc95b93b68957cecf6e351bb6a62675df0
nvidia/gm206/gr/sw_ctx.bin          nvidia/gm200/gr/sw_ctx.bin          5592  bf11e39dfc6b516319bf8834ae74619b89f86993b629b32e372f2d37101fa3a1
nvidia/gm206/gr/sw_method_init.bin  nvidia/gm200/gr/sw_method_init.bin  10800 6372e2f6f547d7bd086beb066ce46ac379795f95c38eeeedd9e13c7b32515b24
nvidia/gm206/gr/sw_nonctx.bin       nvidia/gm200/gr/sw_nonctx.bin       1440  bd9bd74512a6e4e6c255575c059b85e09635f6a4e9033458d5515899fb63b277
LICENCE.nvidia                      LICENSES/LICENCE.nvidia             6212  bc5225a57f49c5249dcf238e4ae6437811677a2a8a7f579c3d839e058653ee44
"

OUT=$(mkdir -p "$1" && cd "$1" && pwd)
T=$(mktemp -d "$OUT/.fetch.XXXXXX"); trap 'rm -rf "$T"' EXIT

ok() { [ -f "$1" ] && [ "$(stat -c %s "$1")" = "$2" ] && echo "$3  $1" | sha256sum -c --status - 2>/dev/null; }

fetched=0 present=0
while read -r name src size sha; do
	[ -n "$name" ] || continue
	dst=$OUT/$name
	if ok "$dst" "$size" "$sha"; then present=$((present + 1)); continue; fi
	tmp=$T/$(echo "$src" | tr / _)
	if ! ok "$tmp" "$size" "$sha"; then
		got=0
		for m in "${MIRRORS[@]}"; do
			# shellcheck disable=SC2059
			url=$(printf "$m" "$src")
			rm -f "$tmp"
			if curl -fsSL --retry 3 --max-filesize 1048576 -o "$tmp" "$url" && ok "$tmp" "$size" "$sha"; then
				got=1; break
			fi
			echo "fetch-firmware: $src from ${url%%\?*}: missing or not the pinned file" >&2
		done
		[ $got = 1 ] || { echo "fetch-firmware: $src: no mirror gave the file with SHA-256 $sha; refusing" >&2; exit 1; }
		fetched=$((fetched + 1))
	fi
	mkdir -p "$(dirname "$dst")"
	cp "$tmp" "$dst.part" && mv "$dst.part" "$dst"
	ok "$dst" "$size" "$sha" || { echo "fetch-firmware: $dst does not check after copying; refusing" >&2; exit 1; }
done <<< "$FILES"
echo "linux-firmware $COMMIT (tag 20261124)" > "$OUT/.source"
echo "fetch-firmware: linux-firmware $COMMIT: $present present, $fetched fetched, all SHA-256 checked, in $OUT"
