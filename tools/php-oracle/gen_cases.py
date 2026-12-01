#!/usr/bin/env python3
"""Generates the differential-testing corpus (tests/fixtures/*.cases.json)."""
import json, sys

def t(v):
    if v is None: return {"t": "null"}
    if isinstance(v, bool): return {"t": "bool", "v": v}
    if isinstance(v, int): return {"t": "int", "v": v}
    if isinstance(v, float): return {"t": "float", "v": v}
    if isinstance(v, str): return {"t": "string", "v": v}
    if isinstance(v, list): return {"t": "array", "v": [[t(i), t(x)] for i, x in enumerate(v)]}
    if isinstance(v, dict): return {"t": "array", "v": [[t(k), t(x)] for k, x in v.items()]}
    raise TypeError(v)

POOL = [None, True, False, 0, 1, -1, 2, 7, 9223372036854775807, 0.0, 0.5, 2.5, -1.5, 1e20,
        "", "0", "1", "abc", "1.5", " 1", "12abc", "ABC", [], [1, 2], [1, "a"], {"x": 1}]

BINARY = ["+", "-", "*", "/", "%", "**", "|", "&", "^", "<<", ">>", "==", "===", "!=", "!==",
          "<", ">", "<=", ">=", "~", "..", "in", "not in", "contains", "starts with",
          "ends with", "&&", "||", "and", "or", "xor", "matches"]
UNARY = ["-a", "+a", "~a", "!a", "not a", "a ? 1 : 2", "a ?: 'x'", "a ?? 'x'", "a[0]", "a['x']",
         "a?.[0]", "count(a)", "min(a)", "max(a)", "min(a, 1)", "max(a, 1)", "a ? a : 0"]

eval_cases = []
for a in POOL:
    for u in UNARY:
        eval_cases.append({"expr": u, "values": {"a": t(a)}, "evalOnly": True})
    for b in POOL:
        for op in BINARY:
            eval_cases.append({"expr": f"a {op} b", "values": {"a": t(a), "b": t(b)}, "evalOnly": True})

SYNTAX = r'''
1
1.5
.5
1.
1e3
1E-3
1_000
1_000.5
9223372036854775807
9223372036854775808
"foo"
'foo'
"a\"b"
'a\'b'
"a\nb"
"\x41\101"
'\\'
""
true
FALSE
null
NULL
foo
1 + 2
1 +
(1 + 2) * 3
1 + 2 * 3
2 ** 3 ** 2
-2 ** 2
-(2) ** 2
!true
not true
not true and false
-1
+1
~1
- 1
1 - -1
1 -1
1..3
1 .. 3
a..b
[1, 2, 3]
[1, 2, 3,]
[]
[,]
[1 2]
{a: 1}
{'a': 1, "b": 2}
{1: 'a', 2: 'b'}
{(1 + 2): 3}
{a: 1,}
{}
{: 1}
{a 1}
{a: 1
[1, 2
1)
(1
a ? b : c
a ? b
a ?: c
a ? : c
a ?? b
a ?? b ?? c
a ? b : c ? d : e
a ?? b ? c : d
a.b
a.b.c
a.b()
a.b(1, 2)
a?.b
a?.b()
a?.[1]
a.[1]
a[1]
a[1][2]
a['b']
a.b[1].c
a.not
a.matches
a.in
a.contains()
a.1
a.'b'
1.a
foo(1)
foo(1, 2)
foo()
foo(1,)
foo(1 2)
foo(
min(1, 2)
max([1, 2])
count([1, 2, 3])
fooo(1)
mim(1)
1 in [1, 2]
1 not in [1, 2]
'abc' contains 'b'
'abc' starts with 'a'
'abc' ends with 'c'
'abc' matches '/b/'
'abc' matches 'b'
1 in[1]
a in(b)
a andb
a and(b)
1 xor 0
1 and 0 or 1
1 or 0 and 0
true && false || true
1 | 2 & 3 ^ 4
1 << 2 >> 1
1 == 1.0
1 === 1.0
1 != 2
1 !== 1
'a' ~ 'b' ~ 'c'
1 ~ 2
/* comment */ 1
1 /* c */ + /* d */ 2
1 /* unclosed
1 / 2 / 4
"unterminated
'unterminated
1 @ 2
1 # 2
$a
a = 1
a b
1 2
(
)
[
]
{
}
?
:
a ? b : 
 
a
(a)
((a))
(a).b
(a)[0]
[1,2][0]
{a:1}.a
{a:1}['a']
'abc'[0]
'abc'.length
1.5.foo
(1).foo
(1)[0]
"é"
é
é + 1
a_b
_a
a1
1a
true.a
null.a
true ?? 1
a ?? b.c
a.b ?? c
a[0] ?? 'x'
a.b.c ?? 'x'
a?.b ?? 'x'
a ?? b ?: c
(a ?? b) ?: c
a ? b ?? c : d
1 ?: 2 ?: 3
true ? 1
false ? 1
true ? : 2
-a ** 2
!a == b
not a == b
-a + b
a - -b
~a ~ b
a == b == c
a < b < c
a ** b ** c
a - b - c
a / b / c
1 < 2 == true
1 + 2 ~ 3
1 ~ 2 + 3
"a" ~ 1 + 2
1 * 2 % 3
5 % 3
5 % 0
5 / 0
5.0 / 0
0 / 5
"5" + "3"
"5" ~ "3"
[1, 2] + [3]
[1] == [1]
[1] === [1]
{a: 1} == {a: 1}
[1, 2, 3][-1]
[1, 2, 3][1.7]
[1, 2, 3]['1']
[1, 2, 3][true]
[1, 2, 3][null]
[1, 2, 3][[]]
[[1]][0][0]
{(1): 'a'}[1]
{(-1): 'a'}
{(1.5): 'a'}
{(true): 'a'}
{(null): 'a'}
{('1'): 'a'}
{('01'): 'a'}
{(1): 'a', '1': 'b'}
{a: 1, a: 2}
[1, 2, 3] == [1, 2, 3]
2 ** -1
2 ** 62
2 ** 63
2 ** 64
(-2) ** 63
0 ** 0
7 % -3
-7 % 3
7.5 % 2
1 << 63
1 << 64
1 >> 64
-1 >> 64
1 << -1
9223372036854775807 + 1
-9223372036854775807 - 2
9223372036854775807 * 2
-(-9223372036854775807 - 1)
0.1 + 0.2
1e15
1e14 + 0.5
1e100
-0.0
0.00001
123456789012345678
1.0
100.0
1e15 ~ ''
0.1 + 0.2 ~ ''
1e25 ~ ''
true ~ ''
null ~ 'x'
[] ~ 'x'
1 == '1'
1 == '1.0'
'abc' == 0
null == false
null == 0
null == ''
'0' == false
'' == false
[] == false
'a' < 'b'
'a' < 'B'
'10' < '9'
'10' < '9a'
10 < '9a'
null < 1
null < -1
true > 5
[1] < [2]
[1, 2] > [3]
'abc' <=> 'abd'
1 <=> 2
"abc" matches "/^[a-z]+$/"
"abc" matches "/B/i"
"abc" matches "#b#"
"abc" matches "(b)"
"abc" matches "/b"
"abc" matches "/b/z"
"abc" matches ""
"abc" matches 5
1 matches '/1/'
null matches '/^$/'
"a.c" matches "/a\\.c/"
"abc" matches "/(?<x>b)/"
"abc" matches "/b/ "
"abc" matches " /b/"
"abc" contains ""
"abc" contains 1
1 contains 1
12 contains 2
[] contains 1
"abc" starts with ""
"abc" ends with ""
null contains ""
1 in [1.0]
'1' in [1]
null in [0]
1 in 'abc'
1 in {a: 1}
[1] in [[1]]
1 not in []
1..1
3..1
-1..1
'a'..'e'
'e'..'a'
'1'..'3'
1.5..4
1..2.5
1.0..3
'a'..3
''..'a'
[]..1
1..100
min(1, 2, 3)
min([1, 2, 3])
min([])
min()
min(1)
min('a', 1)
min([1, 2], [1, 3])
max(1, 2.5)
max('10', '9')
max('abc', 0)
max(null, false)
count([])
count({a: 1})
count(1)
count('abc')
count()
count([1], [2])
abs(1)
'a'['0']
1[0]
null[0]
null.a
null?.a
null?.a.b
null?.a.b()
null?.[0]
null?.[0][1]
null?.a[0]
null?.a?.b
null?.a ?? 1
null.a ?? 1
null[0] ?? 1
1 .a ?? 1
[][0]
[][0] ?? 5
[][0].a ?? 5
{a: {b: 1}}.a.b
{a: {b: 1}}['a']['b']
{a: {b: 1}}.a ?? 1
{a: {b: 1}}['a']['c']
{a: {b: 1}}['x']['y'] ?? 7
{a: {b: 1}}['x']['y']
{a: 1}['a']
{a: 1}['b']
{a: 1}['b'] ?? 'dflt'
'abc'[1] ?? 'x'
'abc'[10] ?? 'x'
'abc'['a'] ?? 'x'
1[0] ?? 'x'
true[0] ?? 'x'
true[0]
true.a ?? 'x'
true.a
a.b ?? 'x'
a['x'] ?? 'y'
a.b.c ?? 'y'
a?.b.c
a.b?.c
a?.b?.c
'  ' ~ 'x'
"tab\there"
"nul\0byte"
"\\\"quote\""
'it''s'
"a" "b"
true false
1.2.3
1..2..3
1...2
.
..
,
,1
a,
a ,
?.
??
? ?
a ? ? b : c
a ?. b
a ? .5 : 1
a ?.5 : 1
a ?.b : 1
a?.5:1
'''.strip("\n").split("\n")

def names_for(expr):
    return {"a": t(1), "b": t(2), "c": t(3), "d": t(4), "e": t(5)}

syntax_cases = [{"expr": e, "values": names_for(e)} for e in SYNTAX]
# also without any variables, so that "Variable not valid" errors are covered
syntax_cases += [{"expr": e, "values": {}} for e in SYNTAX if any(ch.isalpha() for ch in e)]

json.dump(eval_cases, open(sys.argv[1] + "/eval.cases.json", "w"), separators=(",", ":"))
json.dump(syntax_cases, open(sys.argv[1] + "/syntax.cases.json", "w"), separators=(",", ":"))
print(len(eval_cases), len(syntax_cases))
