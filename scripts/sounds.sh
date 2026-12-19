#!/usr/bin/env bash
set -euo pipefail

mkdir -p sounds
stage=$(mktemp -d sounds/.recordings.XXXXXXXX)
trap 'rm -rf "$stage"' EXIT

cut_recording() {
    local name=$1 start=$2 duration=$3 preview=$4 measured
    curl -fsSL -o "$stage/source.mp3" "https://cdn.freesound.org/previews/$preview-hq.mp3"
    ffmpeg -nostdin -loglevel error -xerror -ss "$start" -t "$duration" -i "$stage/source.mp3" \
        -c copy -map_metadata -1 "$stage/$name.mp3"
    measured=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$stage/$name.mp3")
    # Stream copy rounds both ends to MP3 frame boundaries.
    if ! awk -v actual="$measured" -v expected="$duration" 'BEGIN {exit !(actual >= expected - 0.1 && actual <= expected + 0.1)}'; then
        echo "$name measured $measured seconds, expected $duration" >&2
        exit 1
    fi
}

cut_recording typing 1 24 588/588650_6529953
cut_recording fire 146 45 734/734248_2391840
cut_recording river 14 45 459/459412_627541
cut_recording tide 109 45 868/868874_1661766
cut_recording clear_day 3.5 45 440/440807_8523759
cut_recording clear_night 64 45 522/522299_9084007
cut_recording cloud 52 45 460/460178_4817223
cut_recording rain 179.5 45 678/678435_801011
cut_recording snow 8.5 45 117/117136_732072
cut_recording storm 3 45 425/425174_8323418
cut_recording thunder 0 18.5 347/347562_5481182
cut_recording fog 13.5 45 443/443061_6229882
cut_recording foghorn 4 14 128/128093_2338241
cut_recording wind 69.5 45 150/150174_229898
cut_recording ink 3 45 482/482167_4838691
cut_recording aquarium 74 45 878/878754_9892794
cut_recording embers 17 45 662/662891_14083205
cut_recording constellations 27 45 587/587907_288104
cut_recording bonsai 22 45 469/469596_1481531
cut_recording murmuration 18 45 717/717445_97550
cut_recording city 73 45 342/342878_627541
cut_recording drive 41 45 237/237374_1502374
cut_recording study 72 45 833/833924_15636277
cut_recording hourglass 5 45 520/520467_6667441
cut_recording matrix 50 45 543/543757_5378175
cut_recording pipes 23 45 155/155515_181941
cut_recording life 72 45 729/729390_14953219
cut_recording noise 21 45 637/637826_612689
cut_recording solar 10 45 864/864695_15636277

rm "$stage/source.mp3"
mv "$stage"/*.mp3 sounds/
