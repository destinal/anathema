#!/bin/bash
# host tests of the portable core on the simulated chip; OUT = where the program goes
set -e
cd "$(dirname "$0")"; B=${OUT:-.}/hgt_test
${CXX:-c++} -std=gnu++17 -g -O1 -Wall -fsanitize=address,undefined hgt_test.cpp ../hgt.cpp ../hgt_eu.cpp -o "$B"
"$B" "$@"
