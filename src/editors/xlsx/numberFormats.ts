/** The number formats the controls offer. A cell can have any other. */
export const NUMBER_FORMATS = [
  { value: 'General', label: 'General' },
  { value: '0', label: 'Number (1234)' },
  { value: '#,##0.00', label: 'Number (1,234.00)' },
  { value: '"$"#,##0.00', label: 'Currency ($1,234.00)' },
  { value: '0%', label: 'Percent (12%)' },
  { value: '0.00%', label: 'Percent (12.34%)' },
  { value: 'yyyy-mm-dd', label: 'Date (2026-01-31)' },
  { value: 'm/d/yyyy', label: 'Date (1/31/2026)' },
  { value: 'mmm d, yyyy', label: 'Date (Jan 31, 2026)' },
  { value: 'h:mm AM/PM', label: 'Time (9:30 AM)' },
  { value: '0.00E+00', label: 'Scientific (1.23E+03)' },
  { value: '@', label: 'Text' },
]
