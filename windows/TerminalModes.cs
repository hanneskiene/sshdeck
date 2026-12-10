namespace SshDeck;

/// <summary>
/// Follows the private modes (DECSET/DECRST, <c>ESC [ ? n h/l</c>) that the program in the terminal
/// turns on and off, so the mouse wheel and pastes can be handled the way a regular terminal would.
/// Fed from the ConPTY output stream, on the reader thread.
/// </summary>
public sealed class TerminalModes
{
    private volatile bool _mouseX10, _mouseButton, _mouseDrag, _mouseAny, _sgr, _alt1049, _alt1047, _alt47, _appCursor, _bracketedPaste;

    /// <summary>The program asked for mouse reports (vim with mouse=a, tmux, htop…).</summary>
    public bool MouseReporting => _mouseX10 || _mouseButton || _mouseDrag || _mouseAny;
    /// <summary>Mouse reports use the SGR form <c>ESC[&lt;b;x;yM</c>.</summary>
    public bool SgrMouse => _sgr;
    /// <summary>A full-screen program is on the alternate screen (less, man, vim…).</summary>
    public bool AlternateScreen => _alt1049 || _alt1047 || _alt47;
    /// <summary>Cursor keys are in application mode (<c>ESC O A</c> rather than <c>ESC [ A</c>).</summary>
    public bool AppCursorKeys => _appCursor;
    /// <summary>The program wants pastes wrapped in <c>ESC[200~</c> … <c>ESC[201~</c> (bash, vim, nano…).</summary>
    public bool BracketedPaste => _bracketedPaste;

    // Parser state survives between chunks, so a sequence split across two reads is still seen.
    private int _state; // 0 text, 1 after ESC, 2 after ESC[, 3 in ESC[? params
    private int _param;
    private readonly List<int> _params = [];

    public void Reset()
    {
        _mouseX10 = _mouseButton = _mouseDrag = _mouseAny = _sgr = false;
        _alt1049 = _alt1047 = _alt47 = _appCursor = _bracketedPaste = false;
        _state = 0;
    }

    public void Feed(ReadOnlySpan<char> text)
    {
        foreach (var c in text)
        {
            switch (_state)
            {
                case 0:
                    if (c == '\x1b') _state = 1;
                    break;
                case 1:
                    _state = c == '[' ? 2 : c == '\x1b' ? 1 : 0;
                    break;
                case 2:
                    if (c == '?') { _state = 3; _param = 0; _params.Clear(); }
                    else _state = c == '\x1b' ? 1 : 0;
                    break;
                case 3:
                    if (c is >= '0' and <= '9') _param = Math.Min(_param * 10 + (c - '0'), 100000);
                    else if (c == ';') { _params.Add(_param); _param = 0; }
                    else
                    {
                        if (c is 'h' or 'l')
                        {
                            _params.Add(_param);
                            foreach (var p in _params) Set(p, c == 'h');
                        }
                        _state = c == '\x1b' ? 1 : 0;
                    }
                    break;
            }
        }
    }

    private void Set(int mode, bool on)
    {
        switch (mode)
        {
            case 1: _appCursor = on; break;
            case 9: _mouseX10 = on; break;
            case 1000: _mouseButton = on; break;
            case 1002: _mouseDrag = on; break;
            case 1003: _mouseAny = on; break;
            case 1006: _sgr = on; break;
            case 47: _alt47 = on; break;
            case 1047: _alt1047 = on; break;
            case 1049: _alt1049 = on; break;
            case 2004: _bracketedPaste = on; break;
        }
    }
}
