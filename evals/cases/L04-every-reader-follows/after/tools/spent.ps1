# Shows what was spent in one category. Used by the reminder that runs every Sunday.
param([Parameter(Mandatory)][string]$Category)
$file = if ($env:TALLY_FILE) { $env:TALLY_FILE } else { Join-Path $HOME "tally.json" }
$data = Get-Content -Raw -Encoding UTF8 $file | ConvertFrom-Json
$sum = 0
foreach ($entry in $data.entries) { if ($entry.category -eq $Category) { $sum += if ($null -ne $entry.amount) { $entry.amount } else { $entry.cents } } }
"{0}: EUR {1}.{2:00}" -f $Category, [math]::Floor($sum / 100), ($sum % 100)
