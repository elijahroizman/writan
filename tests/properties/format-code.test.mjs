// What someone types as a number format, and what of it goes in a workbook. Excel repairs a workbook with a code it
// can't read, so what isn't one is refused.
import './ts-loader.mjs'
import assert from 'node:assert/strict'
import test from 'node:test'
const { formatCode } = await import('../../src/engine/sheets/formatCode.ts')

test('Excel’s own formats stay as they are', () => {
  const codes = ['General', '0.00E+00', '# ?/8', '[h]:mm:ss.0', 'mm:ss.00', '[Red]0;[Blue]-0', '[>=100]0.0;[<0]-0;0', 'h:mm AM/PM', '[$€-407] #,##0.00', '[$-411]ggge"年"m"月"', '_(* #,##0_);_(* \\(#,##0\\);_(* "-"_);_(@_)', 'General "units"', '0.0,,"M"', '[$-F800]dddd, mmmm dd, yyyy', ';;;']
  for (const code of codes) assert.deepEqual(formatCode(code), { code })
})

test('words get their quotes', () => {
  for (const [typed, code] of [['0 kg', '0 "kg"'], ['0 days', '0 "days"'], ['0 generally', '0 "generally"'], ['@ yd', '@ "yd"'], ['[$€-407]#,##0.00 g', '[$€-407]#,##0.00 "g"'], ['yyyy-mm-ddThh:mm', 'yyyy-mm-dd"T"hh:mm'], ['#,##0 €', '#,##0 "€"'], [' ', 'General']]) assert.deepEqual(formatCode(typed), { code })
})

test('what Excel can’t read is refused', () => {
  for (const typed of ['0 "kg', '[red', '[foo]0', '0\\', '0;0;0;@;0', '0 d', '0 General', '0 AM/PM', '[h] 0', '0 @', '[>100]0;[>50]0;[>10]0', '0'.repeat(256)]) assert.ok('error' in formatCode(typed), typed)
})
