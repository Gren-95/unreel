# Completions for unreel.

function __unreel_ctl
    set -l words (commandline -opc)
    test "$words[2]" = ctl
end

# Whether ctl's command is the one named, so its value comes next.
function __unreel_ctl_value
    set -l words (commandline -opc)
    test "$words[2]" = ctl -a "$words[-1]" = "$argv[1]"
end

function __unreel_ctl_needs_command
    set -l words (commandline -opc)
    test "$words[2]" = ctl
    and string match -qr '^(ctl|--music|--window)$' -- $words[-1]
end

# Playing
complete -c unreel -n 'test (count (commandline -opc)) -eq 1' -a ctl -d 'Ask a player that runs'
complete -c unreel -n 'not __unreel_ctl' -l shuffle -d 'In another order each time'
complete -c unreel -n 'not __unreel_ctl' -l repeat -x -a 'one all off' -d 'Repeat the file or the list'
complete -c unreel -n 'not __unreel_ctl' -l no-window -d 'Background music'
complete -c unreel -n 'not __unreel_ctl' -l start -x -d 'Begin at a time, such as 1:30'
complete -c unreel -n 'not __unreel_ctl' -l no-resume -d 'Begin videos at the start'
complete -c unreel -n 'not __unreel_ctl' -l paused -d 'Begin paused'
complete -c unreel -n 'not __unreel_ctl' -l speed -x -a '0.5 0.75 1 1.25 1.5 2' -d Speed
complete -c unreel -n 'not __unreel_ctl' -l volume -x -a '25 50 75 100' -d 'Volume in percent'
complete -c unreel -n 'not __unreel_ctl' -l mute -d 'Begin with the sound off'
complete -c unreel -n 'not __unreel_ctl' -l fullscreen -d 'Begin fullscreen'
complete -c unreel -n 'not __unreel_ctl' -l sub -r -F -d 'Subtitle file'
complete -c unreel -n 'not __unreel_ctl' -l no-subs -d 'Begin without subtitles'
complete -c unreel -n 'not __unreel_ctl' -l sub-lang -x -a 'et en' -d 'Subtitles to prefer'
complete -c unreel -n 'not __unreel_ctl' -l audio-lang -x -a 'et en' -d 'Sound to prefer'
complete -c unreel -n 'not __unreel_ctl' -s h -l help -d Help
complete -c unreel -n 'not __unreel_ctl' -l version -d Version

# ctl
complete -c unreel -n '__unreel_ctl; and not __unreel_ctl_value open' -f
complete -c unreel -n __unreel_ctl_needs_command -l music -d 'The background music'
complete -c unreel -n __unreel_ctl_needs_command -l window -d 'A player with a window'
complete -c unreel -n __unreel_ctl_needs_command \
    -a 'play pause toggle stop next previous raise quit seek volume speed repeat shuffle fullscreen open status'
complete -c unreel -n '__unreel_ctl_value repeat' -a 'one all off'
complete -c unreel -n '__unreel_ctl_value shuffle' -a 'on off'
complete -c unreel -n '__unreel_ctl_value fullscreen' -a 'on off toggle'
complete -c unreel -n '__unreel_ctl_value status' -l json -d 'For scripts'
