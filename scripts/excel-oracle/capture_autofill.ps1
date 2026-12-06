param(
    [Parameter(Mandatory)]
    [string]$InputPath,

    [Parameter(Mandatory)]
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$inputFile = (Resolve-Path -LiteralPath $InputPath).Path
$outputFile = $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($OutputPath)
if (Test-Path -LiteralPath $outputFile) {
    throw "Output already exists: $outputFile"
}

$excel = New-Object -ComObject Excel.Application
$book = $null
try {
    $excel.DisplayAlerts = $false
    $excel.AutomationSecurity = 3
    $book = $excel.Workbooks.Open($inputFile, 0, $true)
    $inputs = $book.Worksheets.Item('Inputs')
    $expected = $book.Worksheets.Item('Excel')
    $expected.UsedRange.Clear()
    $language = $excel.LanguageSettings.LanguageID(2)
    $expected.Range('A1').Formula = "Windows Excel $($excel.Version) build $($excel.Build), UI language $language"

    for ($row = 2; $row -le $inputs.UsedRange.Rows.Count; $row++) {
        $columns = $inputs.Range("B${row}").Value2.Split(':')
        $firstSeed = if ($columns.Count -eq 2) { $columns[0] } else { 'C' }
        $lastSeed = $columns[-1]
        $seedRange = "${firstSeed}${row}:${lastSeed}${row}"
        [void]$inputs.Range($seedRange).Copy($expected.Range($seedRange))
        [void]$expected.Range($seedRange).AutoFill($expected.Range("C${row}:H${row}"), 0)
    }

    $book.SaveAs($outputFile, 51)
} finally {
    if ($book) { $book.Close($false) }
    $excel.Quit()
    [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($excel)
}
