Output "/home/ardaaras/antigravity/projects/desktop/vesper/assets/bloatradar-demo.gif"
Source "/home/ardaaras/antigravity/configs/vhs/tokyo-night.tape"

Set Height 560

Type "bloatradar"
Enter
Sleep 3s

Type "ps -eo comm,rss,pid --sort=-rss | awk 'NR==1 || /vesper/' | head -n 5"
Enter
Sleep 2.5s
