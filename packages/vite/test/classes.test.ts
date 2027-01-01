// Which classes a stylesheet has a rule for. Wrong here means a style is offered that does nothing.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { classesIn } from '../src/classes.ts'

const has = (css: string, ...names: string[]) => assert.deepEqual([...classesIn(css)].sort(), names.sort(), css)

test('finds rules in minified CSS, in layers, lists and conditions', () => {
  has('.a{color:red}.b,.c{color:red}', 'a', 'b', 'c')
  has('@layer base,utilities;@layer utilities{.p-4{padding:1rem}@media (width>=48rem){.p-6{padding:2rem}}}', 'p-4', 'p-6')
  has('/*! x */@charset "utf-8";@import "a.css";.a{color:red}', 'a')
  has('.a:hover{color:red}.b>.c{color:red}.d::before{content:"x"}', 'a', 'b', 'd')
  has(':where(.space-y-4>:not(:last-child)){margin:0}:is(.x>*){margin:0}', 'space-y-4', 'x')
  has('#root .a{color:red}#root{.b{color:red}& .c{color:red}}html body .d{color:red}', 'a', 'b', 'c', 'd')
})

test('reads escaped names', () => {
  has('.md\\:p-4{padding:0}.w-1\\/2{width:50%}.p-1\\.5{padding:0}.\\32xl\\:p-2{padding:0}.\\32 xs{padding:0}', 'md:p-4', 'w-1/2', 'p-1.5', '\u{32}xl:p-2', '2xs')
  has('.grid-cols-\\[1fr\\,2fr\\]{color:red}.\\!p-9{padding:0}.\\{x\\}{color:red}', 'grid-cols-[1fr,2fr]', '!p-9', '{x}')
  has('.dark\\:a:where(.dark,.dark *){color:red}', 'dark:a')
})

test('leaves out names that no rule is for', () => {
  has('.card .a{color:red}.b.wide{color:red}.c[data-x]{color:red}h1.d{color:red}.sr{.e{color:red}}', 'card', 'sr')
  has('.x{--y:".a{}";background:url(b.png);background:url(data:image/png;base64,{.b{})}/* .c{color:red} */', 'x')
  has('@media print{.a{color:red}}@media only print{.b{color:red}}@keyframes k{0.5%{color:red}}')
  has('._p-4_1x2y{padding:0}.p-40{padding:0}', '_p-4_1x2y', 'p-40')
  has('')
})
