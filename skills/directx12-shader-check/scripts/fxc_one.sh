#!/bin/sh
# fxc_one.sh <seconds> <niceness> <job folder>
# One compile of fxc_check.sh, which gives it the folder last (xargs appends it): fxcrun.exe reads in.hlsl and args.txt
# from where it runs, and result.txt gets "<exit status> <seconds>" (124: over the time limit).
set -eu
limit=$1
niceness=$2
cd "$3"
start=$(date +%s)
status=0
WINEDEBUG=-all timeout "$limit" nice -n "$niceness" wine fxcrun.exe > messages.txt 2>&1 || status=$?
echo "$status $(($(date +%s) - start))" > result.txt
