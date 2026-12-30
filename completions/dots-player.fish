# Completions for dots-player.

function __dots_player_ctl
    set -l words (commandline -opc)
    test "$words[2]" = ctl
end

# Whether ctl's command is the one named, so its value comes next.
function __dots_player_ctl_value
    set -l words (commandline -opc)
    test "$words[2]" = ctl -a "$words[-1]" = "$argv[1]"
end

function __dots_player_ctl_needs_command
    set -l words (commandline -opc)
    test "$words[2]" = ctl
    and string match -qr '^(ctl|--music|--window)$' -- $words[-1]
end

# Playing
complete -c dots-player -n 'test (count (commandline -opc)) -eq 1' -a ctl -d 'Ask a player that runs'
complete -c dots-player -n 'not __dots_player_ctl' -l shuffle -d 'In another order each time'
complete -c dots-player -n 'not __dots_player_ctl' -l repeat -x -a 'one all off' -d 'Repeat the file or the list'
complete -c dots-player -n 'not __dots_player_ctl' -l no-window -d 'Background music'
complete -c dots-player -n 'not __dots_player_ctl' -l start -x -d 'Begin at a time, such as 1:30'
complete -c dots-player -n 'not __dots_player_ctl' -l no-resume -d 'Begin videos at the start'
complete -c dots-player -n 'not __dots_player_ctl' -l paused -d 'Begin paused'
complete -c dots-player -n 'not __dots_player_ctl' -l speed -x -a '0.5 0.75 1 1.25 1.5 2' -d Speed
complete -c dots-player -n 'not __dots_player_ctl' -l volume -x -a '25 50 75 100' -d 'Volume in percent'
complete -c dots-player -n 'not __dots_player_ctl' -l mute -d 'Begin with the sound off'
complete -c dots-player -n 'not __dots_player_ctl' -l fullscreen -d 'Begin fullscreen'
complete -c dots-player -n 'not __dots_player_ctl' -l sub -r -F -d 'Subtitle file'
complete -c dots-player -n 'not __dots_player_ctl' -l no-subs -d 'Begin without subtitles'
complete -c dots-player -n 'not __dots_player_ctl' -l sub-lang -x -a 'et en' -d 'Subtitles to prefer'
complete -c dots-player -n 'not __dots_player_ctl' -l audio-lang -x -a 'et en' -d 'Sound to prefer'
complete -c dots-player -n 'not __dots_player_ctl' -s h -l help -d Help
complete -c dots-player -n 'not __dots_player_ctl' -l version -d Version

# ctl
complete -c dots-player -n '__dots_player_ctl; and not __dots_player_ctl_value open' -f
complete -c dots-player -n __dots_player_ctl_needs_command -l music -d 'The background music'
complete -c dots-player -n __dots_player_ctl_needs_command -l window -d 'A player with a window'
complete -c dots-player -n __dots_player_ctl_needs_command \
    -a 'play pause toggle stop next previous raise quit seek volume speed repeat shuffle fullscreen open status'
complete -c dots-player -n '__dots_player_ctl_value repeat' -a 'one all off'
complete -c dots-player -n '__dots_player_ctl_value shuffle' -a 'on off'
complete -c dots-player -n '__dots_player_ctl_value fullscreen' -a 'on off toggle'
complete -c dots-player -n '__dots_player_ctl_value status' -l json -d 'For scripts'
