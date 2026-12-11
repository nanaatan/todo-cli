#!/usr/bin/env bash
# Unit, misuse and abuse tests for ./todo. Runs against a throwaway store in test/.tmp.
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
T="${TODO_BIN:-$HERE/../todo}"
export TODO_ROOT="$HERE/.tmp"
pass=0; fail=0

reset() { rm -rf "$TODO_ROOT"; mkdir -p "$TODO_ROOT"; }
ok() { if "$@" >/dev/null 2>&1; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL (expected success): $*"; fi; }
bad() { if "$@" >/dev/null 2>&1; then fail=$((fail+1)); echo "FAIL (expected error): $*"; else pass=$((pass+1)); fi; }
eq() { if [ "$1" = "$2" ]; then pass=$((pass+1)); else fail=$((fail+1)); echo "FAIL $3: got [$1] want [$2]"; fi; }
field() { awk -v k="$2" 'NR>1&&/^---$/{exit} index($0,k": ")==1{print substr($0,length(k)+3)}' "$TODO_ROOT/tasks/$(printf %04d "$1").md"; }
count() { ls "$TODO_ROOT/tasks" | grep -c '\.md$' || true; }

# --- unit: normal use ---
reset
eq "$($T add "Tubes M2" priority=A tags=aat,kuliah deadline="2026-11-20 23:59" effort=20:00)" 1 "add returns id"
eq "$($T add "Sub" parent=1)" 2 "second id"
eq "$(field 1 priority)" A "priority set"
eq "$(field 1 tags)" aat,kuliah "tags set"
eq "$(field 2 parent)" 1 "parent set"
eq "$(field 2 priority)" B "default priority"
ok $T set 2 priority=C effort=0:30
eq "$(field 2 priority)" C "set priority"
ok $T start 1;          eq "$(field 1 status)" next "start"
ok $T wait 2 "nunggu";  eq "$(field 2 status)" wait "wait"
ok $T done 2 "beres";   eq "$(field 2 status)" done "done"
[ -n "$(field 2 closed)" ] && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL closed stamp"; }
ok $T set 2 status=todo; eq "$(field 2 closed)" "" "reopen clears closed"
ok $T cancel 2 "batal"; eq "$(field 2 status)" cancelled "cancel"
ok $T note 1 "baris catatan"
grep -q '^baris catatan$' "$TODO_ROOT/tasks/0001.md" && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL note body"; }
ok $T log 1 "progres"
grep -q '^- \[.*\] progres$' "$TODO_ROOT/tasks/0001.md" && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL log line"; }
eq "$($T list | wc -l)" 1 "list hides closed"
eq "$($T list --all | wc -l)" 2 "list --all"
eq "$($T list tag=aat | wc -l)" 1 "filter tag"
eq "$($T list tag=aa | wc -l)" 0 "tag filter is exact"
eq "$($T list priority=C --all | wc -l)" 1 "filter priority"

# --- unit: ids past 0007/0009 (leading zeros must not be read as octal) ---
reset
for i in $(seq 1 12); do $T add "t$i" >/dev/null; done
eq "$($T add "t13")" 13 "id after 12 tasks"
ok $T set 8 priority=A; ok $T set 09 priority=A; ok $T show 0010
eq "$(field 9 priority)" A "id 09 addressable"
eq "$($T list | wc -l)" 13 "list shows all 13"

# --- unit: next ranking and flags ---
reset
$T add "no deadline" priority=A >/dev/null
$T add "later" deadline="2099-01-01" priority=A >/dev/null
$T add "late" deadline="2020-01-01 10:00" >/dev/null
$T add "tight" deadline="$(date -d '+3 hours' '+%Y-%m-%d %H:%M')" effort=8:00 >/dev/null
$T add "waiting" deadline="2020-01-01" >/dev/null; $T wait 5 x >/dev/null
out=$($T next)
eq "$(echo "$out" | awk '{print $1}' | tr '\n' ' ')" "3 4 2 1 " "next order"
echo "$out" | grep -q 'late.*OVERDUE' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL overdue flag"; }
echo "$out" | grep -q 'tight.*AT RISK' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL at-risk flag"; }
eq "$($T next 2 | wc -l)" 2 "next N"
reset
$T add "date only" deadline="$(date +%F)" >/dev/null
$T add "today 00:01" deadline="$(date +%F) 00:01" >/dev/null
out=$($T next)
eq "$(echo "$out" | awk '{print $1}' | tr '\n' ' ')" "2 1 " "date-only deadline sorts as end of day"
echo "$out" | grep 'date only' | grep -qv OVERDUE && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL date-only deadline marked overdue"; }

# --- unit: repeating task ---
reset
$T add "rutin" repeat="1 week" scheduled=2026-01-01 >/dev/null
ok $T done 1
eq "$(field 1 status)" todo "repeat stays open"
eq "$(field 1 scheduled)" "$(date -d "$(date +%F) + 1 week" +%F)" "repeat moves scheduled"

# --- misuse: honest mistakes ---
reset
$T add "a" >/dev/null
ok  $T                                   # no command prints help
bad $T frobnicate
bad $T add
bad $T add ""
bad $T show
bad $T show 99
bad $T show abc
bad $T show 0
bad $T show -1
bad $T set 1
bad $T set 1 priority
bad $T set 1 priority=Z
bad $T set 1 status=finished
bad $T set 1 deadline=tomorrow
bad $T set 1 deadline=2026-13-45
bad $T set 1 effort=2h
bad $T set 1 repeat=weekly
bad $T set 1 tags="a b"
bad $T set 1 colour=red
bad $T set 1 id=5
bad $T set 1 created=x
bad $T set 1 parent=99
bad $T set 1 parent=1
bad $T wait 1
bad $T log 1 ""
bad $T note 1 ""
bad $T next many
bad $T list priority
eq "$(field 1 priority)" B "failed set changed nothing"
before=$(count); bad $T add "x" priority=Z; eq "$(count)" "$before" "rejected add leaves no file"
bad $T add "x" deadline=nope
eq "$(count)" "$before" "rejected add (date) leaves no file"
$T add "b" parent=1 >/dev/null; bad $T set 1 parent=2                 # cycle
eq "$(field 1 parent)" "" "cycle rejected"

# --- abuse: hostile input ---
reset
$T add "a" >/dev/null
bad $T add $'evil\nstatus: done'
bad $T set 1 title=$'x\npriority: A'
bad $T set 1 title=$'x\r'
bad $T log 1 $'x\n---\nid: 9'
bad $T note 1 $'x\ny'
bad $T wait 1 $'x\nstatus: done'
eq "$($T show 1 | grep -c '^---$')" 2 "frontmatter intact"
ok $T set 1 title='x\nstatus: done'                                     # literal backslash, not a newline
eq "$(field 1 status)" todo "escaped newline not interpreted"
eq "$(field 1 title)" 'x\nstatus: done' "escaped newline kept literally"
ok $T set 1 title='$(touch pwned) `id` %s %n'
[ ! -e pwned ] && [ ! -e "$TODO_ROOT/pwned" ] && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL command substitution ran"; }
eq "$(field 1 title)" '$(touch pwned) `id` %s %n' "shell/format chars stored literally"
bad $T show ../../etc/passwd
bad $T show "1/../../x"
bad $T show "1; rm -rf /"
bad $T show 00001
bad $T show 10000
bad $T set 1 parent=../1
bad $T set 1 deadline='2026-01-01; rm -rf ~'
bad $T set 1 repeat='1 day; rm -rf ~'
bad $T set 1 tags='a,../b'
ok $T set 1 title="$(head -c 5000 /dev/zero | tr '\0' a)"               # very long title is fine
eq "$(field 1 status)" todo "long title keeps file valid"
echo 'garbage' > "$TODO_ROOT/tasks/notes.md"                           # stray files are ignored
echo 'garbage' > "$TODO_ROOT/tasks/0002.md.tmp"
eq "$($T list | wc -l)" 1 "stray files ignored"
eq "$($T add "c")" 2 "id after stray files"

# --- unit: find ---
reset
$T add "Tindak lanjut Bimbingan 3" >/dev/null
$T add "Laporan KP" >/dev/null; $T note 2 "cek SiKP tiap hari" >/dev/null
$T add "Bimbingan lama" >/dev/null; $T done 3 >/dev/null
eq "$($T find bimbingan | awk '{print $1}' | tr '\n' ' ')" "1 " "find title, case-insensitive, open only"
eq "$($T find bimbingan --all | wc -l)" 2 "find --all"
eq "$($T find sikp | awk '{print $1}')" 2 "find in description"
eq "$($T find todo | wc -l)" 0 "find ignores field names and values"
eq "$($T find title | wc -l)" 0 "find ignores the key name title"
$T log 2 "rahasia-log" >/dev/null
eq "$($T find rahasia-log | wc -l)" 0 "find ignores the log"
bad $T find
bad $T find ""
bad $T find $'a\nb'
ok $T find '.*'; eq "$($T find '.*' | wc -l)" 0 "find is literal, not regex"
ok $T find -- ; ok $T find '-v'
eq "$($T find '[' | wc -l)" 0 "find handles bracket"

# --- unit: notes, editnote, unnote ---
reset
$T add "a" >/dev/null
$T note 1 "satu" >/dev/null; $T note 1 "dua" >/dev/null; $T note 1 "tiga" >/dev/null
eq "$($T notes 1 | tr '\n' '|')" "1  satu|2  dua|3  tiga|" "notes numbered"
ok $T editnote 1 2 "DUA baru"
eq "$($T notes 1 | awk 'NR==2')" "2  DUA baru" "editnote replaces"
ok $T unnote 1 1
eq "$($T notes 1 | tr '\n' '|')" "1  DUA baru|2  tiga|" "unnote deletes and renumbers"
grep -q '^- \[.*\] editnote 2$' "$TODO_ROOT/tasks/0001.md" && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL editnote logged"; }
eq "$(field 1 status)" todo "frontmatter untouched by note edits"
bad $T editnote 1 9 "x"
bad $T editnote 1 0 "x"
bad $T editnote 1 -1 "x"
bad $T editnote 1 abc "x"
bad $T editnote 1 1 ""
bad $T editnote 1 1 $'x\nstatus: done'
bad $T editnote 1 1
bad $T unnote 1 5
bad $T unnote 1
bad $T unnote 99 1
ok $T editnote 1 1 '\nstatus: done $(id)'
eq "$(field 1 status)" todo "editnote escape not interpreted"
$T add "kosong" >/dev/null
eq "$($T notes 2 | wc -l)" 0 "notes of task without description"
bad $T unnote 2 1

# --- unit: tree ---
reset
$T add "root" >/dev/null; $T add "child a" parent=1 >/dev/null; $T add "child b" parent=1 >/dev/null
$T add "grandchild" parent=2 >/dev/null; $T add "other" >/dev/null; $T done 3 >/dev/null
out=$($T tree 1)
eq "$(echo "$out" | awk '{print $1}' | tr '\n' ' ')" "1 2 4 " "tree open only, depth-first"
echo "$out" | grep -q '^    *4 ' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL tree indents grandchild"; }
eq "$($T tree 1 --all | wc -l)" 4 "tree --all"
eq "$($T tree 5 | wc -l)" 1 "tree of a leaf"
bad $T tree
bad $T tree 99
bad $T tree ../1
# a cycle written by hand must not hang the tree
f1="$TODO_ROOT/tasks/0001.md"; awk '{ if ($0 == "parent: ") print "parent: 4"; else print }' "$f1" > "$f1.x" && mv "$f1.x" "$f1"
timeout 10 $T tree 1 >/dev/null 2>&1; eq "$?" 0 "tree survives a hand-made cycle"

# --- after= dependencies and check ---
reset
$T add "pertanyaan" >/dev/null                                   # 1, undated blocker
$T add "requirements" deadline=2026-11-22 after=1 >/dev/null     # 2
$T add "kirim awal" deadline=2026-11-23 >/dev/null               # 3, due after 4
$T add "pakai" deadline=2026-11-21 after=3 >/dev/null            # 4
$T add "rapi" deadline=2026-11-18 >/dev/null                     # 5
$T add "rapi lanjut" deadline=2026-11-20 after=5 >/dev/null      # 6
out=$($T check)
echo "$out" | grep -q '^UNDATED  task 1 .* blocks task 2' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL check undated blocker"; }
echo "$out" | grep -q '^LATE     task 3 .* blocks task 4' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL check late blocker"; }
echo "$out" | grep -q 'task 6' && { fail=$((fail+1)); echo "FAIL check flags a good chain"; } || pass=$((pass+1))
$T next 20 | grep 'requirements' | grep -q 'BLOCKED by 1' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL next shows BLOCKED"; }
$T done 1 >/dev/null
$T next 20 | grep 'requirements' | grep -q BLOCKED && { fail=$((fail+1)); echo "FAIL done blocker still blocks"; } || pass=$((pass+1))
$T check | grep -q 'task 2' && { fail=$((fail+1)); echo "FAIL check counts done blocker"; } || pass=$((pass+1))
ok $T set 6 after=5,3
eq "$(field 6 after)" "5,3" "after list"
bad $T set 5 after=6                 # cycle 5 -> 6 -> 5
bad $T set 5 after=4,6               # cycle through a list
bad $T set 5 after=5
bad $T set 5 after=99
bad $T set 5 after=abc
bad $T set 5 after="1;rm"
bad $T set 5 after="1,"
bad $T set 5 after=../1
bad $T set 5 after=$'1\n2'
eq "$(field 5 after)" "" "rejected after leaves field empty"
rm -f "$TODO_ROOT/tasks/0003.md"     # blocker deleted by hand must not crash
ok $T next 20; ok $T check
$T set 6 after= >/dev/null; $T set 5 after=6 >/dev/null; eq "$(field 5 after)" 6 "after can be cleared and re-pointed"
eq "$($T check)" "LATE     task 6 due 2026-11-20 blocks task 5 due 2026-11-18" "re-pointed chain is checked"
$T set 5 after= >/dev/null
eq "$($T check)" "no chain problems" "clean store reports nothing"

# --- events: add, set, skip, go, rm, list ---
reset
E() { awk -v k="$2" 'NR>1&&/^---$/{exit} index($0,k": ")==1{print substr($0,length(k)+3)}' "$TODO_ROOT/events/$(printf %04d "$1").md"; }
eq "$($T ev add "Makan bareng" start="2026-11-21 12:00" end="2026-11-21 13:30" kind=friends)" 1 "ev add id"
eq "$(E 1 kind)" friends "ev kind"
eq "$($T ev add "Keluarga" start="2026-11-22 18:00")" 2 "ev add without end"
eq "$(E 2 kind)" other "ev default kind"
ok $T ev skip 1 "AAT"; eq "$(E 1 attend)" no "skip"; eq "$(E 1 reason)" AAT "skip reason"
ok $T ev go 1; eq "$(E 1 attend)" yes "go"; eq "$(E 1 reason)" "" "go clears reason"
ok $T ev set 1 attend=maybe
eq "$($T ev list | wc -l)" 2 "ev list"
eq "$($T ev list kind=friends | wc -l)" 1 "ev list kind"
eq "$($T ev list from=2026-11-22 | wc -l)" 1 "ev list from"
eq "$($T ev list to=2026-11-21 | wc -l)" 1 "ev list to"
ok $T ev rm 2; eq "$($T ev list | wc -l)" 1 "ev rm"

# --- events: misuse ---
bad $T ev
bad $T ev frob
bad $T ev add
bad $T ev add ""
bad $T ev add "x"
bad $T ev add "x" start=tomorrow
bad $T ev add "x" start=2026-11-21
bad $T ev add "x" start="2026-13-01 10:00"
bad $T ev add "x" start="2026-11-21 10:00" end="2026-11-21 09:00"
bad $T ev add "x" start="2026-11-21 10:00" kind=party
bad $T ev add "x" start="2026-11-21 10:00" attend=sure
bad $T ev add "x" start="2026-11-21 10:00" uid=abc
bad $T ev add "x" start="2026-11-21 10:00" colour=red
eq "$(ls "$TODO_ROOT/events" | wc -l)" 1 "rejected ev add leaves no file"
bad $T ev set 1 end="2026-11-21 11:00"
eq "$(E 1 end)" "2026-11-21 13:30" "rejected end-before-start set rolls back"
bad $T ev set 1 id=5
bad $T ev skip 1
bad $T ev show 99
bad $T ev show ../1
bad $T ev rm 0
bad $T ev list from=nope
bad $T ev list colour=red
bad $T ev import
bad $T ev import /nonexistent.ics
bad $T ev import "$HERE/run.sh" kind=party

# --- events: abuse ---
bad $T ev add $'x\nattend: no' start="2026-11-21 10:00"
bad $T ev set 1 reason=$'x\n---'
bad $T ev skip 1 $'x\rkind: class'
ok $T ev set 1 title='$(touch pwned) %s'
[ ! -e pwned ] && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL ev command substitution ran"; }
eq "$(E 1 title)" '$(touch pwned) %s' "ev title literal"

# --- ICS import ---
reset
ics="$TODO_ROOT/c.ics"
printf '%s\r\n' 'BEGIN:VCALENDAR' \
 'BEGIN:VEVENT' 'UID:u1' 'SUMMARY:Kelas A' 'DTSTART;TZID="+07:00":20261118T080000' 'DTEND;TZID="+07:00":20261118T100000' 'DESCRIPTION:Bab 1\nBab 2' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u2' 'SUMMARY:Kelas yang' '  sangat panjang' 'DTSTART:20261118T030000Z' 'DTEND:20261118T040000Z' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u3' 'SUMMARY:Libur' 'DTSTART;VALUE=DATE:20261125' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u4' 'SUMMARY:Tanpa mulai' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u5' 'SUMMARY:Waktu rusak' 'DTSTART:2026-11-18 rm -rf' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:../../etc/x' 'SUMMARY:UID jahat' 'DTSTART:20261118T080000' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u7' 'SUMMARY:Injeksi\nattend: no\n---' 'DTSTART:20261118T090000' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u8' 'SUMMARY:Terbalik' 'DTSTART:20261118T100000' 'DTEND:20261118T090000' 'END:VEVENT' \
 'BEGIN:VEVENT' 'UID:u9' 'SUMMARY:$(touch pwned)' 'DTSTART:20261118T110000' 'END:VEVENT' \
 'END:VCALENDAR' > "$ics"
eq "$($T ev import "$ics")" "added 5, updated 0, skipped 4" "import counts (skips missing start, bad time, bad UID, end before start)"
eq "$(E 1 start)" "2026-11-18 08:00" "TZID +07:00 kept as local"
eq "$(E 2 title)" "Kelas yang sangat panjang" "folded line joined"
eq "$(E 2 start)" "$(date -d '2026-11-18 03:00 UTC' '+%Y-%m-%d %H:%M')" "UTC converted to local"
eq "$(E 3 start)" "2026-11-25 00:00" "all-day date"
eq "$(E 1 kind)" class "import default kind"
grep -q '^Bab 1 / Bab 2$' "$TODO_ROOT/events/0001.md" && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL description unescaped"; }
eq "$(E 4 attend)" "" "escaped newline in SUMMARY cannot inject fields"
eq "$(E 4 title)" "Injeksi / attend: no / ---" "injected SUMMARY kept on one line"
eq "$(grep -c '^---$' "$TODO_ROOT/events/0004.md")" 2 "frontmatter intact after hostile SUMMARY"
eq "$(grep -l 'etc/x' "$TODO_ROOT"/events/*.md | wc -l)" 0 "path-like UID rejected"
eq "$(E 5 title)" '$(touch pwned)' "ICS shell text stored literally"
[ ! -e pwned ] && [ ! -e "$TODO_ROOT/pwned" ] && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL ICS command ran"; }
$T ev skip 1 "fokus" >/dev/null
printf '%s\r\n' 'BEGIN:VCALENDAR' 'BEGIN:VEVENT' 'UID:u1' 'SUMMARY:Kelas A pindah' 'DTSTART;TZID="+07:00":20261118T130000' 'DTEND;TZID="+07:00":20261118T150000' 'END:VEVENT' 'END:VCALENDAR' > "$ics"
eq "$($T ev import "$ics")" "added 0, updated 1, skipped 0" "re-import updates by UID"
eq "$(E 1 start)" "2026-11-18 13:00" "re-import moves time"
eq "$(E 1 attend)" no "re-import keeps attend"
eq "$(E 1 reason)" fokus "re-import keeps reason"
eq "$(ls "$TODO_ROOT/events" | wc -l)" 5 "re-import adds no duplicate"
: > "$ics"; eq "$($T ev import "$ics")" "added 0, updated 0, skipped 0" "empty file"
head -c 3000 /dev/urandom > "$ics"; ok $T ev import "$ics"

# --- agenda ---
reset
$T ev add "Kelas" start="2099-11-18 08:00" end="2099-11-18 10:00" kind=class >/dev/null
$T ev add "Makan" start="2099-11-18 12:00" kind=friends >/dev/null
$T ev skip 1 "AAT" >/dev/null
$T add "Tugas jam 9" deadline="2099-11-18 09:00" >/dev/null
$T add "Tugas tanpa jam" deadline=2099-11-18 >/dev/null
$T add "Mulai" scheduled=2099-11-18 >/dev/null
$T add "Selesai" deadline=2099-11-18 >/dev/null; $T done 4 >/dev/null
$T add "Lusa" deadline=2099-11-20 >/dev/null
out=$($T agenda 1 from=2099-11-18)
eq "$(echo "$out" | awk 'NR==1')" "$(date -d 2099-11-18 "+%a %d %b")" "agenda day header"
eq "$(echo "$out" | awk 'NR>1{print}' | grep -oE 'Kelas|Makan|Tugas jam 9|Tugas tanpa jam|Mulai' | tr '\n' ' ')" "Mulai Kelas Tugas jam 9 Makan Tugas tanpa jam " "agenda order by time, no-time deadlines last"
echo "$out" | grep -q 'x Kelas.*skip: AAT' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL agenda skip mark"; }
echo "$out" | grep -q 'Selesai' && { fail=$((fail+1)); echo "FAIL agenda shows done task"; } || pass=$((pass+1))
echo "$out" | grep -q 'Lusa' && { fail=$((fail+1)); echo "FAIL agenda shows out of range"; } || pass=$((pass+1))
eq "$($T agenda 3 from=2099-11-18 | grep -c 'Lusa')" 1 "agenda range"
$T add "Telat" deadline=2020-01-01 >/dev/null
$T agenda 1 | awk 'NR==1' | grep -q Overdue && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL overdue section"; }
bad $T agenda 0
bad $T agenda abc
bad $T agenda from=nope
bad $T agenda from=2026-02-30
bad $T agenda 9999
rm -rf "$TODO_ROOT"; mkdir -p "$TODO_ROOT"
eq "$($T agenda)" "nothing scheduled" "agenda on empty store"

# --- alarms ---
reset
$T add "Absen AAT" alarm="2020-01-01 17:00" >/dev/null
$T add "Nanti" alarm="2099-01-01 17:00" >/dev/null
$T add "Tanpa alarm" >/dev/null
eq "$($T alarms | wc -l)" 1 "only the past alarm fires"
$T alarms | grep -q '^ALARM 2020-01-01 17:00 #1 Absen AAT$' && pass=$((pass+1)) || { fail=$((fail+1)); echo "FAIL alarm line"; }
eq "$($T next | head -1 | cut -c1-5)" ALARM "next shows alarm first"
eq "$($T list | head -1 | cut -c1-5)" ALARM "list shows alarm first"
ok $T done 1
eq "$($T alarms | wc -l)" 0 "closed task no alarm"
ok $T set 1 status=todo
ok $T ack 1
eq "$($T alarms | wc -l)" 0 "ack silences"
eq "$(field 1 alarm)" "" "ack clears field"
bad $T set 2 alarm=nope
bad $T ack 99

reset
rm -rf "$TODO_ROOT"
echo "passed $pass, failed $fail"
[ $fail -eq 0 ]
