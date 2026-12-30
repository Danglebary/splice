while IFS='"' read -r _ key _ value _; do
    if [ "$key" = "version" ]; then
        needed=$value
    fi
done < "$CLAUDE_PLUGIN_ROOT/.claude-plugin/plugin.json"

found=$(splice --version 2> /dev/null)
IFS='. '
set -- ${found#"splice "} $needed

verdict=missing
if [ "$#" -eq 6 ]; then
    while [ "$#" -gt 3 ] && [ "$1" -eq "$4" ]; do
        shift
    done
    if [ "$#" -eq 3 ] || [ "$1" -gt "$4" ]; then
        verdict=present
    fi
fi

if [ "$verdict" = "missing" ]; then
    echo "{\"systemMessage\": \"The splice plugin needs splice $needed or newer on the PATH, and it isn't there. To install it: https://github.com/Danglebary/splice#install\"}"
fi
