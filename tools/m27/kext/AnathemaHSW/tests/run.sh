#!/bin/bash
# host tests of the portable core and of the user client's backend on the simulated chip; OUT = where the programs go
set -e
cd "$(dirname "$0")"; B=${OUT:-.}
F="-std=gnu++17 -g -O1 -Wall -fsanitize=address,undefined"
${CXX:-c++} $F hgt_test.cpp ../hgt.cpp ../hgt_eu.cpp ../hgt_parse.cpp -o "$B/hgt_test"
${CXX:-c++} $F accel_test.cpp ../accel_hsw.cpp ../hgt.cpp ../hgt_eu.cpp ../hgt_parse.cpp -o "$B/accel_test"
${CXX:-c++} $F parse_test.cpp ../hgt_parse.cpp -o "$B/parse_test"
"$B/hgt_test" "$@"
"$B/accel_test"

"$B/parse_test" 5
