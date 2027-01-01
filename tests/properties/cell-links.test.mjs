// What a link on a cell may open (src/lib/linkAddress.ts):
//
//   node --test tests/properties/cell-links.test.mjs

import './ts-loader.mjs'
import assert from 'node:assert/strict'
import { test } from 'node:test'

globalThis.window ??= globalThis
globalThis.location ??= { search: '', origin: 'http://localhost' }
const { filePath, linkAddress } = await import('../../src/lib/linkAddress.ts')
const { joinPath } = await import('../../src/lib/platform.ts')
const { picturePath } = await import('../../src/lib/markdownPictures.ts')

test('what’s typed becomes the address someone means', () => {
  const place = (text) => text === 'Sheet2!A1'
  for (const [typed, address] of [
    ['example.com', 'https://example.com'],
    [' https://example.com/a#b ', 'https://example.com/a#b'],
    ['example.com/report.pdf', 'https://example.com/report.pdf'],
    ['ana@example.com', 'mailto:ana@example.com'],
    ['#Sheet2!A1', '#Sheet2!A1'],
    ['Sheet2!A1', '#Sheet2!A1'],
    ['../plans/2026.docx', '../plans/2026.docx'],
    ['C:\\plans\\2026.docx', 'C:\\plans\\2026.docx'],
    ['javascript:alert(1)', null],
    ['ms-msdt:/id', null],
  ])
    assert.equal(linkAddress(typed, place), address, typed)
})

test('a file link is found from the workbook’s folder', () => {
  for (const [address, book, path] of [
    ['Other%20file.xlsx', '/home/ana/Book.xlsx', '/home/ana/Other file.xlsx'],
    ['../plans/2026.docx#part', '/home/ana/Book.xlsx', '/home/plans/2026.docx'],
    ['100%.docx', '/home/ana/Book.xlsx', '/home/ana/100%.docx'],
    ['..\\2026.docx', 'C:\\Users\\Ana\\Book.xlsx', 'C:\\Users\\2026.docx'],
    ['file:///C:/plans/2026.docx', 'D:\\Book.xlsx', 'C:/plans/2026.docx'],
    ['file:///home/ana/2026.docx', '/Book.xlsx', '/home/ana/2026.docx'],
    ['file://localhost/home/ana/2026.docx', '/Book.xlsx', '/home/ana/2026.docx'],
    ['2026.docx', 'remote:box:/home/Book.xlsx', 'remote:box:/home/2026.docx'],
  ])
    assert.equal(filePath(address, book), path, address)
})

test('nothing is asked for from another computer', () => {
  for (const address of ['\\\\server\\share\\a.docx', '//server/share/a.docx', 'file://server/share/a.docx', 'file:////server/share/a.docx', 'file:\\\\server\\share\\a.docx', '%5C%5Cserver%5Cshare%5Ca.docx', '%2F%2Fserver/a.docx', 'file:///%5C%5Cserver/a.docx', '/\\server\\a.docx', 'file:///C:/a%00.docx', 'smb://server/a.docx', '\\\\?\\UNC\\server\\a.docx'])
    for (const book of ['C:\\Book.xlsx', '/home/Book.xlsx', null]) assert.equal(filePath(address, book), null, address)
  // A path of this computer's isn't one of the server's a workbook is on.
  assert.equal(filePath('/etc/a.txt', 'remote:box:/home/Book.xlsx'), null)
})

test('a path from a network folder stays on its server', () => {
  for (const [dir, rel, path] of [
    ['\\\\nas\\docs\\notes', 'pics/a.png', '\\\\nas\\docs\\notes\\pics\\a.png'],
    ['\\\\nas\\docs', 'a.png', '\\\\nas\\docs\\a.png'],
    ['\\\\nas\\docs\\notes', '../../../../evil/share/a.png', '\\\\nas\\docs\\evil\\share\\a.png'],
    ['remote:box:\\\\nas\\docs', '..\\a.png', 'remote:box:\\\\nas\\docs\\a.png'],
  ])
    assert.equal(joinPath(dir, rel), path, rel)
})

test('a note’s picture is read from this computer, never from a server the note names', () => {
  for (const [src, note, path] of [
    ['pics/a%20b.png', '/home/ana/note.md', '/home/ana/pics/a b.png'],
    ['/home/ana/a.png', '/home/bo/note.md', '/home/ana/a.png'],
    ['C:/Users/Ana/a.png', 'D:\\note.md', 'C:/Users/Ana/a.png'],
    ['C:%5CUsers%5CAna%5Ca.png', 'D:\\note.md', 'C:\\Users\\Ana\\a.png'],
    ['//evil/share/a.png', 'D:\\note.md', null],
    ['/%5Cevil/share/a.png', 'D:\\note.md', null],
    ['%5C%5Cevil%5Cshare%5Ca.png', 'D:\\note.md', null],
    ['../..//??/UNC/evil/share/a.png', 'D:\\note.md', null],
  ])
    assert.equal(picturePath(src, note), path, src)
})
