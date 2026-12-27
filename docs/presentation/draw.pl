#!/usr/bin/env perl
# Draws the panels of the READMEs and the drawings of the guide into docs/images. Run it from any folder: perl docs/presentation/draw.pl
#
# The name comes from brand/brand.json, the colors from brand/theme.css, the words of the
# application from web/locales, and the rest of the words from words.<language>.txt.
# Each panel has a wide drawing and a small one, for phones. Those who ask their computer
# for less motion see how each scene ends.
use strict;
use warnings;
use utf8;
use open qw(:std :encoding(UTF-8));
use FindBin;
use MIME::Base64;

my $root = "$FindBin::Bin/../..";

sub slurp { my ($path, $layer) = @_; open my $file, '<' . ($layer // ':encoding(UTF-8)'), "$root/$path" or die "$path: $!"; local $/; <$file> }

my $FONT = encode_base64(slurp('brand/typography.woff2', ':raw'), '');
my ($NAME) = slurp('brand/brand.json') =~ /"name":\s*"([^"]+)"/;
my $LOGO = join '', slurp('brand/logo.svg') =~ /(<path.*?\/>)/gs;
my %color = slurp('brand/theme.css') =~ /--([\w-]+):\s*(?:light-dark\([^,]+,\s*)?(#[0-9a-f]{6})/g;

# ---- What is being drawn ----

my ($out, @rules, $count, $loop, %words, %locale);

sub put { $out .= join '', @_; return }
sub inside { my $draw = shift; my $before = $out; $out = ''; $draw->(); my $drawn = $out; $out = $before; $drawn }
sub words { split /\|/, $words{$_[0]} // die("$_[0] is missing"), -1 }
sub term { $locale{$_[0]} // die "$_[0] is missing" }
sub escape { my $text = shift; $text =~ s/&/&amp;/g; $text =~ s/</&lt;/g; $text }

# ---- Motion. Times are seconds within the loop of the scene ----

sub moment { sprintf '%.2f%%', 100 * $_[0] / $loop }
sub motion { my ($frames, $rest) = @_; $count++; push @rules, "\@keyframes k$count\{$frames}.k$count\{animation:k$count ${loop}s infinite;" . ($rest // '') . '}'; "k$count" }
sub group { my ($class, $draw) = @_; put "<g class=\"$class\">", inside($draw), '</g>' }
# The end of the loop: everything leaves at once, and what was there at the start comes back when nothing is left.
sub ending { my ($was, $back) = @_; moment($loop - .25) . "{opacity:$was}" . moment($loop - .1) . '{opacity:0}' . ($back ? '100%{opacity:1}' : '100%{opacity:0}') }
# Appears at a moment, and stays until the end of the loop.
sub appear { my ($at, $draw) = @_; group(motion('0%,' . moment($at) . '{opacity:0}' . moment($at + .15) . ',' . ending(1, 0)), $draw) }
# Is there from the start, and leaves at a moment.
sub leave { my ($at, $draw) = @_; group(motion('0%,' . moment($at) . '{opacity:1}' . moment($at + .15) . ',' . ending(0, 1), 'opacity:0'), $draw) }
# Is there only between two moments.
sub between { my ($from, $to, $draw) = @_; group(motion('0%,' . moment($from) . '{opacity:0}' . moment($from + .15) . ',' . moment($to) . '{opacity:1}' . moment($to + .15) . ',100%{opacity:0}', 'opacity:0'), $draw) }

# ---- Flat pieces ----

sub text { my ($x, $y, $size, $text, %is) = @_;
    put "<text x=\"$x\" y=\"$y\" font-size=\"$size\" fill=\"", $is{fill} // $color{ink}, '"', $is{bold} ? ' font-weight="700"' : '', $is{tight} ? sprintf(' letter-spacing="%.1f"', -$size * .04) : '', $is{anchor} ? " text-anchor=\"$is{anchor}\"" : '', '>', escape($text), '</text>' }
sub lines { my ($x, $y, $size, $step, $lines, %is) = @_; text($x, $y + $_ * $step, $size, $lines->[$_], %is) for 0 .. $#$lines }
sub plate { my ($x, $y, $w, $h, $r, $fill, $stroke) = @_; put "<rect x=\"$x\" y=\"$y\" width=\"$w\" height=\"$h\" rx=\"$r\" fill=\"$fill\"", $stroke ? " stroke=\"$stroke\"" : '', '/>' }
sub button { my ($x, $y, $w, $h, $size, $label, $fill) = @_; plate($x, $y, $w, $h, 14, $fill // $color{accent}); text($x + $w / 2, $y + $h / 2 + $size * .35, $size, $label, fill => $color{'on-accent'}, bold => 1, anchor => 'middle') }
sub heading { my ($key, $x, $y, $size, $small, %is) = @_; my $lines = sub { $is{one} ? join(" ", words($_[0])) : words($_[0]) }; my @title = $lines->("$key.title"); lines($x, $y, $size, $size * 1.04, \@title, bold => 1, tight => 1, %is);
    lines($x + 2, $y + $#title * $size * 1.04 + $small * 1.95, $small, $small * 1.36, [$lines->("$key.text")], fill => $color{soft}, %is) }
sub checkbox { my ($x, $y, $s, $at) = @_; plate($x, $y, $s, $s, $s * .28, $color{ground}, $color{edge});
    appear($at, sub { plate($x, $y, $s, $s, $s * .28, $color{ink}); put sprintf '<path d="M%.1f %.1fl%.1f %.1fl%.1f %.1f" fill="none" stroke="%s" stroke-width="%.1f" stroke-linecap="round" stroke-linejoin="round"/>', $x + $s * .27, $y + $s * .52, $s * .17, $s * .17, $s * .3, -$s * .33, $color{ground}, $s * .11 }) }
sub code { my ($x, $y, $size, $text, $fill) = @_; return unless length $text; put sprintf '<text class="code" x="%s" y="%s" font-size="%s" fill="%s" textLength="%.1f" lengthAdjust="spacingAndGlyphs" xml:space="preserve">%s</text>', $x, $y, $size, $fill, length($text) * $size * .55, escape($text) }
# A line of code that someone types.
sub typed { my ($x, $y, $size, $text, $at, $for, $fill) = @_; my $letters = length $text or return;
    my $class = motion('0%{transform:scaleX(0)}' . moment($at) . "{transform:scaleX(0);animation-timing-function:steps($letters)}" . moment($at + $for) . ',100%{transform:scaleX(1)}', "transform-origin:${x}px 0");
    my $n = $count; gathered(sub { put sprintf '<clipPath id="c%d"><rect class="%s" x="%s" y="%.1f" width="%.1f" height="%.1f"/></clipPath><g clip-path="url(#c%d)">%s</g>', $n, $class, $x, $y - $size * 1.2, $letters * $size * .55 + 2, $size * 1.7, $n, inside(sub { code($x, $y, $size, $text, $fill // $color{ink}) }) }) }

# ---- Pieces with volume, with the projection and the light of the logo ----

my $UNIT = 10;
my %paint = (
    floor => ['#262626', '#181818', '#0b0b0b', '#484848'], tile => ['#363636', '#242424', '#161616', '#505050'],
    white => ['#ffffff', '#d2d2d2', '#9c9c9c', '#8a8a8a'], dark => ['#4a4a4a', '#303030', '#1d1d1d', '#5a5a5a'],
    red => ['#E23A34', '#C4141E', '#8A0D16', '#8A0D16'],
);
sub spot { my ($x, $y, $z) = @_; (($x - $y) * sqrt(3) / 2 * $UNIT, ($x + $y) / 2 * $UNIT - $z * $UNIT) }
sub path { join 'L', map { sprintf '%.1f %.1f', spot(@$_) } @_ }
# The edges are as wide in every scale, so that none is thinner than a pixel and breaks.
our $ZOOM = 1;
sub place { my ($x, $y, $scale, $draw) = @_; local $ZOOM = $ZOOM * $scale; put "<g transform=\"translate($x $y) scale($scale)\" stroke-width=\"", sprintf('%.2f', 1.3 / $ZOOM), '">', inside($draw), '</g>' }
sub face { my ($fill, $stroke, @corners) = @_; put '<path d="M', path(@corners), "z\" fill=\"$fill\"", $stroke ? " stroke=\"$stroke\"" : '', ' stroke-linejoin="round"/>' }
sub stroke { my ($color, $width, @points) = @_; put '<path d="M', path(@points), "\" fill=\"none\" stroke=\"$color\" stroke-width=\"$width\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/>" }
sub box { my ($x, $y, $z, $w, $d, $h, $paint) = @_; my ($top, $left, $right, $line) = @{ $paint{$paint} }; my ($X, $Y, $Z) = ($x + $w, $y + $d, $z + $h);
    face($left, $line, [$x, $Y, $z], [$X, $Y, $z], [$X, $Y, $Z], [$x, $Y, $Z]);
    face($right, $line, [$X, $y, $z], [$X, $Y, $z], [$X, $Y, $Z], [$X, $y, $Z]);
    face($top, $line, [$x, $y, $Z], [$X, $y, $Z], [$X, $Y, $Z], [$x, $Y, $Z]) }
# A cable on the floor. What goes along it starts at a moment, or does not go.
sub cable { my ($at, @points) = @_; stroke('#0b0b0b', 7, @points); stroke($color{accent}, 3, @points); return unless defined $at;
    my $class = motion('0%,' . moment($at) . '{stroke-dashoffset:8;opacity:1}' . moment($at + 1.5) . ',100%{stroke-dashoffset:-100;opacity:1}', 'opacity:0');
    put "<path class=\"$class\" d=\"M", path(@points), "\" pathLength=\"100\" stroke-dasharray=\"8 200\" fill=\"none\" stroke=\"#ffffff\" stroke-width=\"4\" stroke-linecap=\"round\"/>" }
sub server { my ($x, $y, $z, $units, $paint, $lit) = @_; $paint //= 'white'; my $white = $paint eq 'white';
    for my $i (0 .. $units - 1) { my $h = $z + $i * 2.1; my $Y = $y + 5; box($x, $y, $h, 5, 5, 2.1, $paint);
        stroke($white ? '#777777' : '#8a8a8a', 2.4, [$x + .7, $Y, $h + .95], [$x + 2.7, $Y, $h + .95]);
        my $light = sub { face($_[0], '', [$x + 3.7, $Y, $h + .65], [$x + 4.3, $Y, $h + .65], [$x + 4.3, $Y, $h + 1.25], [$x + 3.7, $Y, $h + 1.25]) };
        $light->($white ? '#333333' : '#c8c8c8'); next unless $lit // 1;
        my $blink = ($i * 1.3 + $x * .37) % 3; put "<g class=\"blink b$blink\">", inside(sub { $light->($color{accent}) }), '</g>' } }
sub anvil { my ($x, $y, $z, $scale) = @_; put sprintf '<g transform="translate(%.1f %.1f) scale(%s) translate(-28 -44)" stroke-width=".3" stroke-linejoin="round">%s</g>', spot($x, $y, $z), $scale, $LOGO }
# A screen that looks to the left. What it shows is drawn with (across, up).
sub screen { my ($x, $y, $z, $w, $h, $show) = @_; box($x + $w / 2 - 1.6, $y - 1, $z, 3.2, 3, .4, 'dark'); box($x + $w / 2 - .5, $y, $z + .4, 1, .6, 1.4, 'dark'); box($x, $y, $z + 1.6, $w, .8, $h, 'dark');
    my $Y = $y + .8; face("#0b0b0b", "#5a5a5a", [$x + .4, $Y, $z + 2], [$x + $w - .4, $Y, $z + 2], [$x + $w - .4, $Y, $z + 1.2 + $h], [$x + .4, $Y, $z + 1.2 + $h]); $show->(sub { [$x + $_[0], $Y, $z + 1.6 + $_[1]] }) }
sub terminal { my $at = shift; stroke("#ff5a55", 3, $at->(1.2, 6), $at->(1.8, 5.5), $at->(1.2, 5)); stroke("#f0f0f0", 3, $at->(2.6, 5.5), $at->(6.5, 5.5)); stroke("#8a8a8a", 3, $at->(1.2, 3.9), $at->(5, 3.9)); put q{<g class="blink b1">}, inside(sub { stroke("#f0f0f0", 3, $at->(1.2, 2.4), $at->(2, 2.4)) }), "</g>" }
sub book { my ($x, $y, $z, $paint) = @_; box($x, $y, $z, 14, 13, .5, $paint); box($x + .2, $y + .2, $z + .5, 13.4, 12.4, 1.7, 'white'); stroke('#8a8a8a', 1, [$x + .4, $y + 12.6, $z + $_], [$x + 13.4, $y + 12.6, $z + $_]) for .95, 1.4, 1.8; box($x, $y, $z + 2.2, 14, 13, .5, $paint) }
sub island { my ($w, $d) = @_; box(0, 0, -1.4, $w, $d, 1.4, 'floor') }
# Things that stand on the floor: [x, y, width, depth, what draws it]. Those that are behind go first,
# and two that go through each other are a mistake.
sub stand { my @left = @_; my $behind = sub { my ($a, $b) = @_; $a->[0] + $a->[2] <= $b->[0] || $a->[1] + $a->[3] <= $b->[1] };
    while (@left) { my ($next) = grep { my $i = $_; !grep { $_ != $i && !$behind->($left[$i], $left[$_]) } 0 .. $#left } 0 .. $#left; die "Two pieces go through each other" unless defined $next; (splice @left, $next, 1)->[4]->() } }
# A machine on its own tile, as one of those things.
sub machine { my ($x, $y, $units, $paint) = @_; [$x, $y, 7, 7, sub { box($x, $y, 0, 7, 7, .6, "tile"); server($x + 1, $y + 1, .6, $units, $paint) }] }

# ---- The files ----

my $LANGUAGE;
sub panel { my ($name, $small, $w, $h, $seconds, $draw) = @_; ($out, $count, $loop, @rules) = ('', 0, $seconds);
    $draw->($small);
    my $style = "\@font-face{font-family:I;src:url(data:font/woff2;base64,$FONT);font-weight:400 700}text{font-family:I,system-ui,sans-serif}.code{font-family:ui-monospace,Consolas,Menlo,monospace}\@keyframes b{50%{opacity:.15}}.rests{display:none}.blink{animation:b 2.4s infinite}.b1{animation-delay:-.8s}.b2{animation-delay:-1.6s}" . join('', @rules) . '@media (prefers-reduced-motion:reduce){*{animation:none!important}.moves{display:none}.rests{display:inline}}';
    my $path = "$root/docs/images/$name" . ($small ? '-small' : '') . ($LANGUAGE eq 'en' ? '' : ".$LANGUAGE") . '.svg';
    open my $file, '>:raw:encoding(UTF-8)', $path or die "$path: $!"; print $file "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 $w $h\"><style>$style</style>$out</svg>\n"; close $file }
sub frame { my ($x, $y, $w, $h, $fill) = @_; plate($x + 1, $y + 1, $w - 2, $h - 2, 28, $fill // $color{ground}, $color{line}) }
# ---- What each piece means. It means the same in every illustration ----
#
#   screen      the computer of whoever learns. With windows inside, one with Windows
#   server      a machine of a lab, on; the taller, the bigger. Dark and without lights, a machine that is off
#   router      a network device
#   cabinet     a server of your own, with room for many machines
#   cloud       what is out there: the internet, and the services that are rented in it
#   container   a container
#   anvil       the application
#   parcel      the application, as it is downloaded
#   book        the theory; a pile, a course
#   sheet       a text file that describes a course or an exercise
#   clock       a mock exam
#   disk        what is kept: in white, the disk; in red on top, what you have done
#   disc        the image of a system
#   chip        the processor of your computer, with its virtualization in red
#   coins       what a service charges
#   cable       a network: it only joins computers, machines, network devices, servers and the cloud
#   dots        the application looking at a machine without using its network
#   red edge    where the lab is
#   numbers     joined by a line, the order of the steps; with a white edge, a part that the text explains

# A network device, on its tile. The arrows are those of any drawing of a network.
sub router { my ($x, $y) = @_; [$x, $y, 9, 8, sub { box($x, $y, 0, 9, 8, .6, 'tile'); my ($a, $b, $h) = ($x + 1, $y + 1, 2.6); box($a, $b, .6, 7, 6, 2, 'dark');
    stroke('#c8c8c8', 3, [$a + $_, $b + 6, 1.35], [$a + $_, $b + 6, 1.95]) for map { 1 + $_ * .9 } 0 .. 3; put '<g class="blink b1">', inside(sub { face($color{accent}, '', [$a + 5.5, $b + 6, 1.3], [$a + 6.2, $b + 6, 1.3], [$a + 6.2, $b + 6, 2], [$a + 5.5, $b + 6, 2]) }), '</g>';
    for ([1.2, 5.6, 2.1], [5.8, 1.4, 4]) { my ($from, $to, $at) = @$_; my $way = $to > $from ? -1 : 1; stroke('#f0f0f0', 3, [$a + $from, $b + $at, $h], [$a + $to, $b + $at, $h]); stroke('#f0f0f0', 3, [$a + $to + $way, $b + $at - .9, $h], [$a + $to, $b + $at, $h], [$a + $to + $way, $b + $at + .9, $h]) } }] }
# A server of your own: a cabinet with machines inside.
sub cabinet { my ($x, $y) = @_; [$x, $y, 9, 9, sub { box($x, $y, 0, 9, 9, .6, 'tile'); my ($a, $b) = ($x + 1, $y + 1); box($a, $b, .6, 7, 7, 10.2, 'dark'); my $Y = $b + 7; face('#0b0b0b', '#5a5a5a', [$a + .6, $Y, 1.2], [$a + 6.4, $Y, 1.2], [$a + 6.4, $Y, 10.2], [$a + .6, $Y, 10.2]);
    for my $i (0 .. 3) { my $h = 1.6 + $i * 2.16; face('#d2d2d2', '', [$a + 1, $Y, $h], [$a + 6, $Y, $h], [$a + 6, $Y, $h + 1.7], [$a + 1, $Y, $h + 1.7]); stroke('#777777', 2.4, [$a + 1.6, $Y, $h + .85], [$a + 3.8, $Y, $h + .85]);
        put '<g class="blink b', $i % 3, '">', inside(sub { face($color{accent}, '', [$a + 4.8, $Y, $h + .55], [$a + 5.4, $Y, $h + .55], [$a + 5.4, $Y, $h + 1.15], [$a + 4.8, $Y, $h + 1.15]) }), '</g>' } }] }
sub container { my ($x, $y) = @_; box($x, $y, 0, 7, 7, 5, 'white'); stroke('#a8a8a8', 2.4, [$x + $_, $y + 7, .8], [$x + $_, $y + 7, 4.2]), stroke('#747474', 2.4, [$x + 7, $y + $_, .8], [$x + 7, $y + $_, 4.2]) for map { 1 + $_ } 0 .. 5 }
# What is kept. What you have done is drawn apart, because it can go away.
sub disk { my ($x, $y, $z, $r, $work) = @_; my $h = $r * .52; drum($x, $y, $z + $_ * $h, $r, $h, 'white') for 0, 1; $work->(sub { drum($x, $y, $z + 2 * $h, $r, $h, 'red') }) }
sub coins { my ($x, $y, $n) = @_; drum($x, $y, $_ * .8, 2.7, .8, 'white') for 0 .. $n - 1; my ($X, $Y) = spot($x, $y, $n * .8); put sprintf '<g transform="translate(%.1f %.1f) scale(1.22 .707)"><circle r="20" fill="none" stroke="#8a8a8a" stroke-width="1.6"/><text transform="rotate(45)" y="9" font-size="27" font-weight="700" text-anchor="middle" fill="#333333">$</text></g>', $X, $Y }

# ---- The illustrations. Each one is drawn around the back corner of its island ----

sub forge { box(0, 0, -2, 46, 46, 2, 'floor');
    cable(.6, [8, 38, 0], [38, 38, 0], [38, 8, 0]); cable(2.8, [38, 38, 0], [38, 8, 0], [8, 8, 0]);
    stand([3, 3, 9, 9, sub { box(3, 3, 0, 9, 9, .7, 'tile'); server(5, 5, .7, 5) }], [34, 3, 9, 9, sub { box(34, 3, 0, 9, 9, .7, 'tile'); server(36, 5, .7, 3) }],
        [2.5, 34, 10, 9, sub { box(2.5, 34, 0, 10, 9, .7, 'tile'); screen(3.1, 37.5, .7, 8.8, 7.2, \&terminal) }],
        [13, 13, 20, 20, sub { box(13, 13, 0, 20, 20, 1, 'tile'); box(14.4, 14.4, 1, 17.2, 17.2, .6, 'floor'); anvil(23, 23, 1.6, 3.5) }],
        router(34, 34.5)) }
# Falls from above at a moment, and stays. It is solid before it reaches what is under it.
sub dropped { my ($at, $draw) = @_; group(motion('0%,' . moment($at) . '{transform:translateY(-56px);animation-timing-function:cubic-bezier(.5,0,.9,.6)}' . moment($at + .5) . ',100%{transform:none}'), sub { group(motion('0%,' . moment($at) . '{opacity:0}' . moment($at + .12) . ',100%{opacity:1}'), $draw) }) }
# What has fallen leaves together, so that nothing is seen through the rest.
sub gathered { my $draw = shift; group(motion('0%,' . ending(1, 0)), $draw) }
sub books { island(20, 20); my @books = (['red', 2.5, 3], ['white', 3.4, 2.4], ['dark', 2.8, 3.2]);
    gathered(sub { for my $i (0 .. 2) { my ($paint, $x, $y) = @{ $books[$i] }; dropped(.4 + $i * .7, sub { book($x, $y, $i * 3, $paint); titled(2.8, 3.2, 6) if $i == 2 }) } }) }
sub titled { my ($x, $y, $z) = @_; stroke('#f0f0f0', 5, [$x + 2.8, $y + 3.3, $z + 2.7], [$x + 10.7, $y + 3.3, $z + 2.7]); stroke('#8a8a8a', 5, [$x + 2.8, $y + 5.8, $z + 2.7], [$x + 7.7, $y + 5.8, $z + 2.7]) }
# The file that describes a course, while it is written.
sub course { place(0, 10, 2.2, sub { island(20, 20); sheet(4.5, 3) }) }
# Courses to choose from.
sub shelf { island(46, 46); my $n = 0; my @piles = ([3, 3, 'dark', 'white', 'red'], [25, 3, 'white', 'dark'], [3, 25, 'red', 'dark'], [25, 25, 'white', 'red']); box(@$_[0, 1], 0, 18, 18, .7, 'tile') for @piles;
    gathered(sub { for (@piles) { my ($x, $y, @paint) = @$_;
    for my $i (0 .. $#paint) { my @at = ($x + 2 + $i % 2 * .5, $y + 2.5 - $i % 2 * .4, .7 + $i * 3); dropped(.3 + $n++ * .35, sub { book(@at, $paint[$i]); titled(@at) if $i == $#paint && $paint[$i] ne 'white' }) } } }) }
sub clock { my ($x, $y) = @_; box($x, $y, 0, 11, 9.4, .8, 'tile'); box($x + .4, $y + 3, .8, 10.2, 3.2, 10.4, 'red'); box($x + 4.2, $y + 4, 11.2, 2.6, 1.4, 1, 'white');
    put sprintf '<g transform="matrix(.866 .5 0 1 %.1f %.1f)"><circle r="42" fill="#f4f4f4" stroke="#5F080F" stroke-width="3"/>', spot($x + 5.5, $y + 6.2, 6); put "<path d=\"M0-37V-33\" stroke=\"#777\" stroke-width=\"2.4\" transform=\"rotate(", $_ * 30, ')"/>' for 0 .. 11;
    put '<path d="M0 0V-20" stroke="#111" stroke-width="4.5" stroke-linecap="round" transform="rotate(310)"/><path d="M0 0V-29" stroke="#111" stroke-width="3" stroke-linecap="round" transform="rotate(120)"/><g class="hand"><path d="M0 6V-32" stroke="#d1121c" stroke-width="2.2" stroke-linecap="round"/></g><circle r="3.4" fill="#d1121c"/></g>'; push @rules, '@keyframes hand{to{transform:rotate(360deg)}}.hand{animation:hand 60s steps(60) infinite}' }
sub hall { my $size = shift // 20; island($size, $size); clock($size / 2 - 5.5, $size / 2 - 4.7) }
# The three places in which a lab can be. The one of the moment has a red edge.
my @PLACES = (sub { box(2.5, 2.5, 0, 15, 15, .6, 'tile'); screen(4, 8, .6, 12, 9, sub { my $at = shift; terminal(sub { $at->($_[0] * 1.3, $_[1] * 1.25) }) }) },
    sub { cabinet(5.5, 5.5)->[4]->() },
    sub { put '<g class="float">'; stand(map { my ($x, $y, $w, $d, $h) = @$_; [$x, $y, $w, $d, sub { box($x, $y, 5, $w, $d, $h, 'white') }] } [2, 6, 5, 6, 3], [7, 4, 8, 8, 6.4], [6, 12, 6, 5, 3.4], [15, 6, 4, 5.5, 3.4]); put '</g>'; push @rules, '@keyframes float{50%{transform:translateY(-9px)}}.float{animation:float 5s ease-in-out infinite}' });
sub place_to_be { my $i = shift; my $chosen = motion(join('', map { moment($_ * 2.4 + .2) . ',' . moment($_ * 2.4 + 2.3) . '{opacity:' . ($_ == $i ? 1 : 0) . '}' } 0 .. 2), 'opacity:0');
    island(20, 20); group($chosen, sub { stroke($color{accent}, 5, [0, 20, 0], [20, 20, 0], [20, 0, 0]); stroke($color{accent}, 5, [0, 20, 0], [0, 0, 0], [20, 0, 0]) }); $PLACES[$i]->() }

# ---- A machine that falls apart, and goes back to how it was. fall.pl says how it falls ----

my ($ORDER, @FALL) = map { [split] } split /\r?\n/, slurp('docs/presentation/fall.txt');
my @FACES = ([0, 0], [1, 0], [2, 0], [0, 1], [2, 1], [1, 1]);
# The corner of a unit at a moment, and its three edges. They are a bit taller than what falls, so that
# there is no gap between them when they are in their place.
my $TALL = 2.1;
sub unit { my ($moment, $unit) = @_; my @n = @{ $FALL[$moment] }[$unit * 12 .. $unit * 12 + 11]; my @all = map { [@n[$_ * 3 .. $_ * 3 + 2]] } 0 .. 3; $_ *= $TALL / 1.9 for @{ $all[3] }; @all }
# Points of one of its faces, given from 0 to 1 along its two sides, as they are seen.
sub on_face { my ($moment, $unit, $face, @points) = @_; my ($c, @e) = unit($moment, $unit); my ($axis, $far) = @{ $FACES[$face] }; my ($u, $v) = grep { $_ != $axis } 0 .. 2;
    map { my ($a, $b) = @$_; [spot(map { $c->[$_] + $far * $e[$axis][$_] + $a * $e[$u][$_] + $b * $e[$v][$_] } 0 .. 2)] } @points }
# Above 0 when the face looks this way. It crosses 0 just when it is seen as a line.
sub looks { my ($face, $p) = @_; my ($axis, $far) = @{ $FACES[$face] }; my ($x, $y, $X, $Y) = ($p->[1][0] - $p->[0][0], $p->[1][1] - $p->[0][1], $p->[3][0] - $p->[0][0], $p->[3][1] - $p->[0][1]); ($x * $Y - $y * $X) * ($far ? 1 : -1) * ($axis == 1 ? -1 : 1) }
sub tone { my ($moment, $unit, $face, $off) = @_; my (undef, @e) = unit($moment, $unit); my ($axis, $far) = @{ $FACES[$face] }; my $long = (5, 5, $TALL)[$axis] * ($far ? 1 : -1); my @out = map { $_ / $long } @{ $e[$axis] };
    my $light = sub { my @l = @_; my $sum = 0; $sum += $out[$_] ** 2 * $l[$out[$_] > 0 ? $_ : 3] for 0 .. 2; $sum }; sprintf '#%02x%02x%02x', ($light->(156, 210, 255, 110) * (1 - $off) + $light->(46, 62, 84, 36) * $off) x 3 }
sub points { join ' ', map { join ',', map { sprintf('%.1f', $_) =~ s/\.0$//r =~ s/^-0$/0/r } @$_ } @_ }
my @SQUARE = ([0, 0], [1, 0], [1, 1], [0, 1]);
# What a unit has in its front: a slot and a light.
my @SLOT = ([.14, .44], [.54, .44], [.54, .56], [.14, .56]); my @LIGHT = ([.74, .34], [.86, .34], [.86, .66], [.74, .66]);
# It as it is at a moment, without motion.
sub still { my ($moment, $off, $light) = @_; for my $unit (@$ORDER) { for my $face (0 .. 5) { my @p = on_face($moment, $unit, $face, @SQUARE); next unless looks($face, \@p) > 0;
    put '<polygon points="', points(@p), '" fill="', tone($moment, $unit, $face, $off), '" stroke="#6e6e6e" stroke-linejoin="round"/>'; put '<polygon fill="#777777" points="', points(on_face($moment, $unit, 5, @SLOT)), '"/><polygon points="', points(on_face($moment, $unit, 5, @LIGHT)), '" fill="', $light // '#333333', '"/>' if $face == 5 } } }
# Changes an attribute of what has it inside: [second, value], from the start to the end of the loop. The corners of
# two faces go together all the way, which a matrix in CSS does not do.
sub change { my ($what, $jumps, @keys) = @_; unshift @keys, [0, $keys[0][1]] if $keys[0][0] > 0; push @keys, [$loop, $keys[-1][1]] unless $jumps || $keys[-1][0] == $loop;
    "<animate attributeName=\"$what\" dur=\"${loop}s\" repeatCount=\"indefinite\"" . ($jumps ? ' calcMode="discrete"' : '') . ' keyTimes="' . join(';', map { sprintf('%.4f', $_->[0] / $loop) =~ s/\.?0+$//r } @keys) . '" values="' . join(';', map { $_->[1] } @keys) . '"/>' }
sub mishap { my ($from, $back) = (1.8, 5.1); island(24, 24); box(7, 7, 0, 10, 10, .7, 'tile');
    # It falls as it is written, and goes back faster.
    my @when = map { [$from + $_ / 24, $_] } 0 .. $#FALL; push @when, map { [$back + ($#FALL - $_) / $#FALL * .8, $_] } reverse grep { $_ % 2 == 0 } 0 .. $#FALL;
    my $lit = change('opacity', 0, [$from, 1], [$from + .1, 0], [$back + .8, 0], [$back + .9, 1]);
    put '<g class="moves">'; for my $unit (@$ORDER) { for my $face (0 .. 5) { my @p = map { [on_face($_->[1], $unit, $face, @SQUARE)] } @when; my @looks = map { looks($face, $_) } @p; next unless grep { $_ > 0 } @looks;
        # It is seen from the instant in which it stops being a line.
        my @seen = [0, $looks[0] > 0 ? 'visible' : 'hidden']; for my $i (1 .. $#when) { next if ($looks[$i] > 0) == ($looks[$i - 1] > 0); my ($low, $high) = (0, 1);
            for (1 .. 20) { my $half = ($low + $high) / 2; my $at = looks($face, [map { my $n = $_; [map { $p[$i - 1][$n][$_] * (1 - $half) + $p[$i][$n][$_] * $half } 0, 1] } 0 .. 3]); ($at > 0) == ($looks[$i] > 0) ? $high = $half : $low = $half }
            push @seen, [$when[$i - 1][0] + $high * ($when[$i][0] - $when[$i - 1][0]), $looks[$i] > 0 ? 'visible' : 'hidden'] }
        my @tones = map { my ($at, $i) = @{ $when[$_] }; my $off = $i / 8; [$at, tone($i, $unit, $face, $off > 1 ? 1 : $off)] } grep { $_ % 2 == 0 || $when[$_][1] == 0 || $when[$_][1] == $#FALL } 0 .. $#when;
        my $moving = sub { my @on = @_; my @keys = map { [$_->[0], points(on_face($_->[1], $unit, $face, @on))] } @when; @keys = map { $keys[$_] } grep { my $i = $_; !$i || $i == $#keys || $keys[$i][1] ne $keys[$i - 1][1] || $keys[$i][1] ne $keys[$i + 1][1] } 0 .. $#keys; "$keys[0][1]\"" . '%s>' . change('points', 0, @keys) };
        put '<g', @seen > 1 || $looks[0] <= 0 ? (' visibility="', $seen[0][1], '">', @seen > 1 ? change('visibility', 1, @seen) : '') : '>', '<polygon stroke="#6e6e6e" stroke-linejoin="round" points="', sprintf($moving->(@SQUARE), " fill=\"$tones[0][1]\""), change('fill', 0, @tones), '</polygon>';
        put '<polygon points="', sprintf($moving->(@SLOT), ' fill="#777777"'), '</polygon><polygon points="', sprintf($moving->(@LIGHT), ' fill="#333333"'), "</polygon><g>$lit<polygon points=\"", sprintf($moving->(@LIGHT), " class=\"blink b" . $unit % 3 . "\" fill=\"$color{accent}\""), '</polygon></g>' if $face == 5; put '</g>' } }
    put '</g><g class="rests">'; still(0, 0, $color{accent}); put '</g>' }

# ---- The demonstrations ----

# Three values that change, as in each attempt.
sub reels { my ($x, $bottom, $wide, $rh, $k, $fill, $line, $soft) = @_; my @rows = words('varied.rows');
    for my $i (0 .. 2) { my $y = $bottom - (3 - $i) * ($rh + 14 * $k) + 14 * $k; plate($x, $y, $wide, $rh, 16, $fill // $color{ground}, $line // $color{line}); text($x + 24 * $k, $y + $rh / 2 + 8 * $k, 24 * $k, $rows[$i], fill => $soft // $color{soft});
        my @values = words("varied.$i"); my @at = map { $_ + $i * .18 } 2.4, 4.8, 7.4; my $steps = join '', map { my $n = $_; ($n ? moment($at[$n - 1] + .5) : '0%') . ',' . moment($at[$n]) . sprintf('{transform:translateY(%.0fpx);animation-timing-function:cubic-bezier(.7,0,.2,1)}', -$n * $rh) } 0 .. 2; $steps .= moment($at[2] + .5) . sprintf(',100%%{transform:translateY(%.0fpx)}', -3 * $rh);
        put "<clipPath id=\"v$i\"><rect x=\"$x\" y=\"", $y + 2, "\" width=\"$wide\" height=\"", $rh - 4, "\"/></clipPath><g clip-path=\"url(#v$i)\">"; group(motion($steps), sub { text($x + $wide - 24 * $k, $y + $_ * $rh + $rh / 2 + 9 * $k, 27 * $k, $values[$_ % 3], bold => 1, anchor => 'end', fill => $fill ? $color{'on-accent'} : $color{ink}) for 0 .. 3 }); put '</g>' } }
sub restore { my ($middle, $y, $k) = @_; my ($w, $h) = (300 * $k, 58 * $k); my @button = ($middle - $w / 2, $y, $w, $h, 22 * $k, term('points.restore')); plate(@button[0 .. 3], 14, $color{raised}, $color{edge}); text($middle, $y + $h / 2 + 8 * $k, 22 * $k, $button[5], bold => 1, anchor => 'middle'); put('<g class="moves" opacity="0">', change('opacity', 0, [4.6, 0], [4.7, 1], [5.1, 1], [5.2, 0])); button(@button); put('</g>') }
sub countdown { my ($x, $y, $big) = @_; my $step = $big * .62; my $at = 0; for (split //, '0:39:4') { text($x + $at, $y, $big, $_, bold => 1); $at += $_ eq ':' ? $big * .3 : $step }
    put '<clipPath id="digit"><rect x="', $x + $at - 4, '" y="', $y - $big * .85, "\" width=\"$step\" height=\"$big\"/></clipPath><g clip-path=\"url(#digit)\"><g class=\"count\">"; text($x + $at, $y + $_ * $big * 1.2, $big, 9 - $_, bold => 1) for 0 .. 9; put '</g></g>'; push @rules, sprintf '@keyframes count{to{transform:translateY(%.0fpx)}}.count{animation:count 10s steps(10) infinite}', -12 * $big }

# An exercise from beginning to end.
my @COMMANDS = (['cd /etc/systemd/system', 1.1], ['sudo cp setup.service panel.service', 1.5], ['sudo sed -i s/8000/8492/ panel.service', 1.7], ['sudo sed -i s/setup/panel/ panel.service', 1.7], ['sudo systemctl enable --now panel', 1.5], ['systemctl is-active panel', 1.2], ['active']);
sub exercise { my ($small, $top, $bottom) = @_; my $s = $small ? 28 : 21; my ($x, $wide) = $small ? (24, 672) : (40, 460); my @task = words('practice.task');
    my $tall = 92 + @task * $s * 1.45; plate($x, $top, $wide, $tall, 16, $color{plate}, $color{line}); text($x + 24, $top + 46, $s + 3, words('practice.name'), bold => 1); lines($x + 24, $top + 92, $s, $s * 1.45, \@task, fill => $color{soft});
    my ($tx, $ty, $tw, $th) = $small ? (24, $top + $tall + 20, 672, 484) : (520, $top, 640, $bottom - $top); plate($tx, $ty, $tw, $th, 16, $color{sunken}, $color{line});
    put "<circle cx=\"", $tx + 26, "\" cy=\"", $ty + 27, "\" r=\"6\" fill=\"$color{accent}\"/>"; text($tx + 44, $ty + 34, $s - 2, 'control', fill => $color{soft}); put "<path d=\"M$tx ", $ty + 54, "h$tw\" stroke=\"$color{line}\"/>";
    my $c = $small ? 25 : 21; my $step = ($th - 115) / 7.7; my ($y, $at) = ($ty + 98, .5); my $prompt = sub { code($tx + 22, $y, $c, '$', $color{mark}) };
    for (@COMMANDS) { my ($command, $for) = @$_; if ($for) { appear($at, $prompt); typed($tx + 22 + $c * 1.1, $y, $c, $command, $at + .2, $for) } else { appear($at, sub { code($tx + 22, $y, $c, $command, $color{soft}) }) } $at += ($for // 0) + .4; $y += $step }
    appear($at, sub { $prompt->(); plate($tx + 22 + $c * 1.1, $y - $c * .85, $c * .55, $c * 1.1, 1, $color{ink}) });
    my $press = $at + .7; my $ry = $small ? $ty + $th + 20 : $top + $tall + 20; my $rh = $bottom - $ry; plate($x, $ry, $wide, $rh, 16, $color{plate}, $color{line});
    my @goals = words('practice.goals'); my $q = $small ? 36 : 28; for (0, 1) { my $gy = $ry + ($small ? 30 : 28) + $_ * ($small ? 60 : 48); checkbox($x + 24, $gy, $q, $press + .8 + $_ * .6); text($x + 40 + $q, $gy + $q * .76, $s, $goals[$_]) }
    my $r = $small ? 58 : $rh > 270 ? 64 : 52; my ($cx, $cy) = ($x + 30 + $r, $ry + $rh - $r - 24); my $around = sprintf '%.1f', 6.2832 * $r;
    my $ring = motion('0%,' . moment($press + .7) . "{stroke-dashoffset:$around;opacity:0}" . moment($press + .75) . "{stroke-dashoffset:$around;opacity:1}" . moment($press + 1.9) . ',' . ending(1, 0) =~ s/\{/{stroke-dashoffset:0;/gr, "stroke-dasharray:$around");
    put "<circle cx=\"$cx\" cy=\"$cy\" r=\"$r\" fill=\"none\" stroke=\"$color{line}\" stroke-width=\"11\"/><circle class=\"$ring\" cx=\"$cx\" cy=\"$cy\" r=\"$r\" fill=\"none\" stroke=\"$color{ink}\" stroke-width=\"11\" transform=\"rotate(-90 $cx $cy)\"/>"; appear($press + 1.5, sub { text($cx, $cy + 10, $r > 55 ? 30 : 26, words('practice.grade'), bold => 1, anchor => 'middle') });
    my ($bx, $bh) = ($cx + $r + 30, $small ? 76 : 60); my @button = ($bx, $cy - $bh / 2, $x + $wide - 26 - $bx, $bh, $s + 2, term('exercise.check'));
    leave($press + .5, sub { button(@button) }); between($press, $press + .4, sub { button(@button, $color{'accent-strong'}) }); appear($press + 1.5, sub { text($bx, $cy - 4, $s + 8, term('exercise.state.passed'), bold => 1); text($bx, $cy + $s + 10, $s, words('practice.points'), fill => $color{soft}) }) }
# A file that someone writes, and the exercise that comes out of it.
sub editor { my ($small, $top, $bottom) = @_; my @code = words('create.code'); my $c = $small ? 22 : 20; my ($x, $wide, $tall) = $small ? (24, 672, 440) : (40, 660, $bottom - $top); plate($x, $top, $wide, $tall, 16, $color{sunken}, $color{line}); text($x + 24, $top + 36, $small ? 26 : 20, words('create.file'), fill => $color{soft}); put "<path d=\"M$x ", $top + 56, "h$wide\" stroke=\"$color{line}\"/>";
    my $step = ($tall - 136) / $#code; my ($at, @done) = (.4); for my $i (0 .. $#code) { my $for = length($code[$i]) * .045; typed($x + 24, $top + 104 + $i * $step, $c, $code[$i], $at, $for, $code[$i] =~ /^\[\[/ ? $color{mark} : $color{ink}); $at += $for + .15; push @done, $at }
    my ($cx, $cy, $cw, $ch) = $small ? (24, $top + $tall + 20, 672, $bottom - $top - $tall - 20) : (720, $top, 440, $tall); my $s = $small ? 30 : 24; plate($cx, $cy, $cw, $ch, 16, $color{plate}, $color{line}); my $m = $cx + 28;
    appear($done[0], sub { text($m, $cy + 60, $s + 8, words('create.name'), bold => 1) }); appear($done[1], sub { text($m, $cy + 116, $s, words('create.task'), fill => $color{soft}) });
    appear($done[5], sub { put "<path d=\"M$cx ", $cy + 154, "h$cw\" stroke=\"$color{line}\"/>"; text($m, $cy + 206, $s, term('exercise.objectives'), bold => 1); plate($m, $cy + 238, $s * 1.35, $s * 1.35, 9, $color{ground}, $color{edge}); text($m + $s * 1.9, $cy + 238 + $s, $s, words('create.goal')) }); appear($done[6], sub { button($m, $cy + $ch - ($small ? 100 : 92), $cw - 56, $small ? 72 : 64, $s, term('exercise.check')) }) }

# ---- The panels: a cover, a story in five steps that a line joins, and two more ----

# The number of a step. The line goes down through the left of the wide ones, and across those that share a row.
sub step { my ($n, $w, $h, $y, $to) = @_; my $x = 64; my $r = 34; my $from = $n == 1 ? $y : 2; my $edge = $w - 2; my $bottom = $h - 2;
    my $line = { down => "M$x ${from}V$bottom", turn => "M$x 2V${y}H$edge", across => "M2 ${y}H$edge", end => "M2 ${y}H$x", stop => "M$x 2V$y" }->{$to}; put "<path d=\"$line\" stroke=\"$color{accent}\" stroke-width=\"4\" fill=\"none\"/><circle cx=\"$x\" cy=\"$y\" r=\"$r\" fill=\"$color{accent}\"/>"; text($x, $y + 12, 34, $n, bold => 1, anchor => 'middle', fill => $color{'on-accent'}) }
# The beginning of a README: this one, that of the standard and that of the catalog, which show it from here.
sub cover { my ($key, $draw, $small) = @_; my ($w, $h) = $small ? (720, 1010) : (1200, 600); frame(0, 0, $w, $h);
    if ($small) { text(360, 84, 40, $NAME, fill => $color{mark}, bold => 1, anchor => 'middle'); heading($key, 360, 180, 88, 32, anchor => 'middle'); return place(360, 590, .84, $draw) }
    put '<svg x="54" y="48" width="58" height="58" viewBox="0 0 64 64" stroke-width=".3" stroke-linejoin="round">', $LOGO, '</svg>'; text(128, 91, 38, $NAME, bold => 1); heading($key, 54, 222, $key eq 'hero' ? 98 : 74, 28); place(862, 134, .8, $draw) }
sub cover_panel { my ($key, $seconds, $draw, $small) = @_; panel($key, $small, $small ? (720, 1010) : (1200, 600), $seconds, sub { cover($key, $draw, @_) }) }
sub learn { my $small = shift; my ($w, $h) = $small ? (720, 780) : (1200, 400); frame(0, 0, $w, $h); step(1, $w, $h, 84, 'down'); heading('learn', 136, $small ? 106 : 108, $small ? 60 : 72, 28); place($small ? (390, 440, 1.25) : (900, 134, 1.1), \&books) }
sub practice { my $small = shift; my ($w, $h) = $small ? (720, 1420) : (1200, 740); frame(0, 0, $w, $h); step(2, $w, $h, 84, 'down'); heading('practice', 136, $small ? 106 : 108, $small ? 60 : 72, 28, one => !$small); exercise($small, $small ? 260 : 200, $h - ($small ? 40 : 40)) }
sub undo { my ($small, $w, $h) = @_; place($small ? (390, 344, 1.14) : ($w / 2, 378, .84), \&mishap); restore($small ? (390, $h - 104, 1.15) : ($w / 2, $h - 78, .84)) }
sub varied { my ($small, $w, $h) = @_; $small ? reels(136, $h - 40, 544, 112, 1.2) : reels(30, $h - 30, $w - 60, 108, .84) }
sub exam { my ($small, $w, $h) = @_; countdown($small ? (136, 374, 84) : (30, 352, 62)); place($small ? (390, 500, 1.3) : ($w / 2, 462, 1.1), sub { hall(16) }) }
# Three steps in a row, and one under the other on a phone.
sub again { my $small = shift; my @steps = ([3, 'undo', \&undo, 'turn'], [4, 'varied', \&varied, 'across'], [5, 'exam', \&exam, 'end']); my ($w, $h) = $small ? (720, 760) : (386, 690);
    for my $i (0 .. 2) { my ($n, $key, $draw, $to) = @{ $steps[$i] }; put '<g transform="translate(', $small ? '0 ' . $i * ($h + 20) : $i * ($w + 21) . ' 0', ')">', inside(sub { frame(0, 0, $w, $h);
        if ($small) { step($n, $w, $h, 84, $i == 2 ? 'stop' : 'down'); heading($key, 136, 106, 60, 28) } else { step($n, $w, $h, 64, $to); heading($key, 30, 160, 44, 22) } $draw->($small, $w, $h) }), '</g>' } }
sub places { my $small = shift; my ($w, $h) = $small ? (720, 1330) : (1200, 650); frame(0, 0, $w, $h); heading('places', 44, $small ? 108 : 98, $small ? 64 : 60, $small ? 32 : 28, one => !$small); my @names = words('places.names');
    for my $i (0 .. 2) { my ($x, $y) = $small ? (190, 390 + $i * 320) : (222 + $i * 378, 248); place($x, $y, .9, sub { place_to_be($i) });
        if ($small) { text(392, $y + 74, 40, $names[$i], bold => 1); lines(392, $y + 122, 30, 40, [words("places.$i")], fill => $color{soft}) }
        else { text($x, $y + 268, 32, $names[$i], bold => 1, anchor => 'middle'); lines($x, $y + 310, 24, 32, [words("places.$i")], fill => $color{soft}, anchor => 'middle') } } }
sub create { my $small = shift; my ($w, $h) = $small ? (720, 1210) : (1200, 640); frame(0, 0, $w, $h); heading('create', 44, $small ? 108 : 98, $small ? 72 : 60, $small ? 32 : 28, one => !$small); editor($small, $small ? 316 : 190, $h - ($small ? 24 : 40)) }

# ---- The guide: a cover for each page, cards that lead to a place, and scenes that explain ----

# What each page is about, as [size of its island, seconds, what draws it].
sub on { my ($x, $y, $z, $scale, $draw) = @_; place(spot($x, $y, $z), $scale, $draw) }
sub sheet { my ($x, $y) = @_; box($x, $y, 0, 11, 14, .5, 'white'); my $at = .4;
    gathered(sub { for ([2.2, 6.4, 6, $color{accent}], [4.8, 9.2, 4, '#777777'], [6.9, 8.4, 4, '#777777'], [9, 9.2, 4, '#777777'], [11.1, 6.2, 4, '#777777']) { my ($down, $to, $width, $ink) = @$_;
        my $class = motion('0%,' . moment($at) . '{stroke-dashoffset:100;opacity:0}' . moment($at + .02) . '{stroke-dashoffset:100;opacity:1}' . moment($at + .6) . ',100%{stroke-dashoffset:0;opacity:1}', 'stroke-dasharray:100'); $at += .8;
        put "<path class=\"$class\" pathLength=\"100\" d=\"M", path([$x + 1.6, $y + $down, .5], [$x + $to, $y + $down, .5]), "\" fill=\"none\" stroke=\"$ink\" stroke-width=\"$width\" stroke-linecap=\"round\"/>" } }) }
sub chip { stroke('#9a9a9a', 4, [$_, 10, 0], [$_, 17.4, 0]), stroke('#9a9a9a', 4, [10, $_, 0], [17.4, $_, 0]) for map { 5.5 + $_ * 1.8 } 0 .. 5; box(4, 4, 0, 12, 12, 1.4, 'dark'); box(7, 7, 1.4, 6, 6, .7, 'red') }
sub parcel { my ($x, $y) = @_; box($x, $y, 0, 10, 10, 7, 'white'); face($color{accent}, '', [$x + 4, $y, 7], [$x + 6, $y, 7], [$x + 6, $y + 10, 7], [$x + 4, $y + 10, 7]); face('#8A0D16', '', [$x + 4, $y + 10, 4.6], [$x + 6, $y + 10, 4.6], [$x + 6, $y + 10, 7], [$x + 4, $y + 10, 7]) }
# A flap of the box, turned some degrees around its side: 0 closes it. Its corners, given from 0 to 1 along the side
# and from the side to its edge.
my %SIDE = (back => [0, 0, 1, 0, 0, 1], left => [0, 0, 0, 1, 1, 0], front => [0, 10, 1, 0, 0, -1], right => [10, 0, 0, 1, -1, 0]);
sub flap { my ($x, $y, $side, $turn, @points) = @_; my ($a, $b, $ax, $ay, $in, $into) = @{ $SIDE{$side} }; my ($c, $s) = (cos($turn / 57.2958), sin($turn / 57.2958));
    map { my ($along, $out) = ($_->[0] * 10, $_->[1] * 5); [$x + $a + $ax * $along + $in * $out * $c, $y + $b + $ay * $along + $into * $out * $c, 7 + $out * $s] } @points }
# Whether its outer side is the one that is seen, and the tone of the one that is seen.
sub flap_tone { my ($side, $turn) = @_; my (undef, undef, undef, undef, $in, $into) = @{ $SIDE{$side} }; my ($c, $s) = (cos($turn / 57.2958), sin($turn / 57.2958)); my @out = (-$in * $s, -$into * $s, $c); my $outer = $out[0] + $out[1] + $out[2] > 0; @out = map { -$_ } @out unless $outer;
    my @light = (156, 210, 255); my $sum = 0; $sum += $out[$_] ** 2 * ($out[$_] > 0 ? $light[$_] : 110) for 0 .. 2; ($outer, sprintf '#%02x%02x%02x', ($sum) x 3) }
# The download arrives, opens, and the application comes out of it.
sub unpacked { my ($x, $y) = @_; my %end = (back => 150, left => 150, front => 222, right => 160); my @whole = ([0, 0], [1, 0], [1, 1], [0, 1]); my @tape = ([.4, 0], [.6, 0], [.6, 1], [.4, 1]);
    my $opens = 1.3; my @mouth = ([$x, $y, 7], [$x + 10, $y, 7], [$x + 10, $y + 10, 7], [$x, $y + 10, 7]);
    # The two of the sides go under the other two, which have the tape along their edge.
    my $draw = sub { my ($side, $moves, $over) = @_; my $late = $side =~ /left|right/ ? 0 : .25; my @when = $moves ? map { my $t = $_ / 16; [$opens + $late + $t * .8, $end{$side} * (1 - (1 - $t) ** 2.4)] } 0 .. 16 : [0, $end{$side}];
        my $shape = sub { my @on = @_; my @keys = map { [$_->[0], join ' ', map { sprintf '%.1f,%.1f', spot(@$_) } flap($x, $y, $side, $_->[1], @on)] } @when; ($keys[0][1], $moves ? change('points', 0, @keys) : '') };
        my @tones = map { [$_->[0], (flap_tone($side, $_->[1]))[1]] } @when; my @seen = map { [$_->[0], (flap_tone($side, $_->[1]))[0] ? 'visible' : 'hidden'] } @when; my ($points, $change) = $shape->(@whole); $change .= change('visibility', 1, @seen) if $over; put "<polygon points=\"$points\" fill=\"$tones[0][1]\" stroke=\"#8a8a8a\" stroke-linejoin=\"round\">$change", $moves ? change('fill', 0, @tones) : '', '</polygon>';
        return unless $side =~ /left|right/ && $moves; ($points, $change) = $shape->([0, .8], [1, .8], [1, 1], [0, 1]); put "<polygon points=\"$points\" fill=\"$color{accent}\">$change", change('visibility', 1, @seen), '</polygon>' };
    my $inside = sub { face('#8a8a8a', '#8a8a8a', @mouth); face('#b4b4b4', '#8a8a8a', $mouth[0], $mouth[1], [$x + 10, $y, 0], [$x, $y, 0]); face('#dcdcdc', '#8a8a8a', $mouth[0], $mouth[3], [$x, $y + 10, 0], [$x, $y, 0]); face('#a6a6a6', '', map { [@$_[0, 1], 5.4] } @mouth) };
    my $walls = sub { my ($X, $Y) = ($x + 10, $y + 10); face('#d2d2d2', '#8a8a8a', [$x, $Y, 0], [$X, $Y, 0], [$X, $Y, 7], [$x, $Y, 7]); face('#9c9c9c', '#8a8a8a', [$X, $y, 0], [$X, $Y, 0], [$X, $Y, 7], [$X, $y, 7]); face('#8A0D16', '', [$x + 4, $Y, 4.6], [$x + 6, $Y, 4.6], [$x + 6, $Y, 7], [$x + 4, $Y, 7]) };
    # The filling. pack.pl says how it moves. A piece is behind the anvil, in front of it or out of the box.
    my ($about, @pieces) = split /\r?\n/, slurp('docs/presentation/pack.txt'); my ($each, $rises, $up, $far) = split / /, $about; @pieces = map { my ($depth, $layers, @keys) = split /\|/; { depth => $depth, layers => [map { [split /:/] } split / /, $layers], keys => [map { /^(\d+) (.*)/; [$opens + $1 / $each, $2] } @keys] } } @pieces; @pieces = sort { $a->{depth} <=> $b->{depth} } @pieces; $pieces[$_]{id} = "p$_" for 0 .. $#pieces; my ($X, $Y) = spot($x, $y, 0);
    my $layer = sub { my ($which, $moves) = @_; put sprintf '<g transform="translate(%.1f %.1f)" fill="none" stroke-linecap="round" stroke-linejoin="round">', $X, $Y; for my $piece (@pieces) { my @in = @{ $piece->{layers} };
            if (!$moves) { put "<polyline class=\"$_\" points=\"$piece->{keys}[-1][1]\"/>" for $in[-1][1] == $which ? qw(edge body light) : (); next } next unless grep { $_->[1] == $which } @in;
            my @seen = map { [$opens + $_->[0] / $each, $_->[1] == $which ? 'visible' : 'hidden'] } @in; put '<g', @in > 1 ? (" visibility=\"$seen[0][1]\">", change('visibility', 1, @seen)) : '>', (map { "<use href=\"#$piece->{id}\" class=\"$_\"/>" } qw(edge body light)), '</g>' } put '</g>' };
    push @rules, '.edge{stroke:#8f8f8f;stroke-width:10.8}.body{stroke:#dcdcdc;stroke-width:8.6}.light{stroke:#fff;stroke-width:5;transform:translate(-.7px,-1.3px)}';
    # The anvil is not seen through the walls, and what hides it does not move with it.
    my $app = sub { my $moves = shift; my @p = map { [spot(@$_)] } @mouth[3, 2, 1]; put sprintf('<clipPath id="mouth"><path d="M%.1f %.1fL%.1f %.1fL%.1f %.1fV%.1fH%.1fz"/></clipPath>', (map { @$_ } @p), $p[0][1] - 400, $p[0][0]), '<g clip-path="url(#mouth)">'; my $draw = sub { anvil($x + 5, $y + 5, 4.4, 2) };
        $moves ? group(motion('0%,' . moment($opens + $rises) . '{transform:translateY(' . 10 * $far . 'px);animation-timing-function:cubic-bezier(.364,0,.636,1)}' . moment($opens + $rises + $up) . ',100%{transform:none}'), sub { put '<g class="float">', inside($draw), '</g>' }) : $draw->(); put '</g>' };
    put '<g class="moves"><defs>', (map { "<polyline id=\"$_->{id}\" points=\"$_->{keys}[0][1]\">" . (@{ $_->{keys} } > 2 ? change('points', 0, @{ $_->{keys} }) : '') . '</polyline>' } @pieces), '</defs>'; gathered(sub { dropped(.4, sub { $inside->(); $draw->($_, 1) for qw(back left);
        group(motion('0%,' . moment($opens) . '{visibility:hidden}' . moment($opens + .01) . ',100%{visibility:visible}'), sub { $layer->(0, 1); $app->(1); $layer->(1, 1) });
        # Until they are halfway up, those of the back are over what is inside.
        $walls->(); $draw->('back', 1, 1); $draw->('front', 1); $draw->('left', 1, 1); $draw->('right', 1); $layer->(2, 1) }) });
    put '</g><g class="rests">'; $inside->(); $draw->($_, 0) for qw(back left); $layer->(0, 0); $app->(0); $layer->(1, 0); $walls->(); $draw->($_, 0) for qw(front right); $layer->(2, 0); put '</g>'; push @rules, '@keyframes float{50%{transform:translateY(-9px)}}.float{animation:float 5s ease-in-out infinite}' }
sub disc { my ($x, $y) = @_; box($x, $y, 0, 13, 13, .8, 'dark'); my ($X, $Y) = spot($x + 6.5, $y + 6.5, .8); put sprintf '<g transform="translate(%.1f %.1f) scale(1.22 .707)"><circle r="44" fill="#f4f4f4" stroke="#8a8a8a" stroke-width="2"/><circle r="17" fill="none" stroke="#9c9c9c" stroke-width="2"/><circle r="11" fill="%s"/><circle r="4" fill="#111111"/></g>', $X, $Y, $color{accent} }
# A cylinder, from the center of its base.
sub drum { my ($x, $y, $z, $r, $h, $paint) = @_; my ($top, $left, $right, $line) = @{ $paint{$paint} }; my ($X, $Y) = spot($x, $y, $z); my ($a, $b, $tall) = ($r * 12.25, $r * 7.07, $h * 10);
    put sprintf '<g transform="translate(%.1f %.1f)" stroke="%s"><path d="M%.1f 0A%.1f %.1f 0 0 0 0 %.1fV%.1fH%.1fz" fill="%s"/><path d="M%.1f 0A%.1f %.1f 0 0 1 0 %.1fV%.1fH%.1fz" fill="%s"/><path d="M0 %.1fV%.1f" stroke="%s" stroke-width="2"/><ellipse cy="%.1f" rx="%.1f" ry="%.1f" fill="%s"/></g>', $X, $Y, $line, -$a, $a, $b, $b, -$tall, -$a, $left, $a, $a, $b, $b, -$tall, $a, $right, $b - 1, $b - $tall, $left, -$tall, $a, $b, $top }
sub desk { my ($x, $y) = @_; [$x, $y, 10, 9, sub { box($x, $y, 0, 10, 9, .7, 'tile'); screen($x + .6, $y + 3.5, .7, 8.8, 7.2, \&terminal) }] }
# The cloud. It floats, so nothing holds it.
sub cloud { my ($x, $y) = @_; put '<g class="float">'; stand(map { my ($a, $b, $w, $d, $h) = @$_; [$x + $a, $y + $b, $w, $d, sub { box($x + $a, $y + $b, 5, $w, $d, $h, 'white') }] } [0, 2, 5, 6, 3], [5, 0, 8, 8, 6.4], [4, 8, 6, 5, 3.4], [13, 2, 4, 5.5, 3.4]); put '</g>'; push @rules, '@keyframes float{50%{transform:translateY(-9px)}}.float{animation:float 5s ease-in-out infinite}' }
my %SCENE = (
    install => [24, 9, sub { box(12.5, 1.5, 0, 10, 10, .01, 'tile'); desk(2, 12.5)->[4]->(); unpacked(12.5, 1.5) }],
    start => [24, 6, sub { cable(1, [7, 17, 0], [18, 17, 0], [18, 7, 0]); stand(machine(14, 3, 4), desk(2, 12.5)) }],
    prepare => [20, 7, sub { chip(); gathered(sub { dropped(.5 + $_ * .6, do { my $i = $_; sub { server(7.5, 7.5, 2.1 + $i * 2.1, 1) } }) for 0 .. 2 }) }],
    labs => [26, 7, sub { cable(.6, [6, 20, 0], [20, 20, 0], [20, 6, 0]); cable(2.6, [6, 20, 0], [6, 6, 0], [20, 6, 0]); stand(machine(2.5, 2.5, 5), machine(16.5, 2.5, 4), machine(2.5, 16.5, 3), router(15.5, 16)) }],
    remote => [32, 7, sub { cable(.6, [8, 27, 0], [26, 27, 0], [26, 8, 0]); cable(2.8, [11.4, 26, 0], [11.4, 10, 0]); box(1.5, 1, 0, 15, 15, .6, 'tile'); desk(3, 22)->[4]->(); cloud(0, 2); cabinet(21.5, 3)->[4]->() }],
    exams => [20, 7, \&hall], problems => [24, 9, \&mishap], create => [20, 7, sub { sheet(4.5, 3) }],
    guide => [31, 7, sub { cable(1, [23.5, 7, 0], [23.5, 23.5, 0]); stand([2, 2, 10, 10, sub { parcel(2, 2) }], desk(18.5, 3.5), [2, 18.8, 11, 9.4, sub { clock(2, 18.8) }], machine(20, 20, 3)) }],
    disc => [20, 7, sub { disc(3.5, 3.5) }], screen => [20, 7, $PLACES[0]], books => [20, 9, \&books], cloud => [20, 7, sub { cloud(2, 4) }], machine => [14, 7, sub { machine(3.5, 3.5, 4)->[4]->() }],
    disk => [20, 7, sub { box(3, 3, 0, 14, 14, .6, 'tile'); disk(10, 10, .6, 5, sub { $_[0]->() }) }], server => [18, 7, sub { cabinet(4.5, 4.5)->[4]->() }],
    away => [28, 7, sub { cabinet(17.5, 2.5)->[4]->(); box(1, 12, 0, 15, 15, .6, 'tile'); cloud(0, 12.5) }],
    account => [24, 7, sub { box(1, 1, 0, 15, 15, .6, 'tile'); cloud(1, 1.5); coins(19.5, 15, 4); coins(13.5, 20, 2) }],
    network => [28, 7, sub { cable(.6, [6, 22, 0], [22, 22, 0], [22, 6, 0]); cable(2.6, [6, 22, 0], [6, 6, 0], [22, 6, 0]); stand(router(2, 2), router(17, 2), router(2, 18), router(17, 18)) }],
    containers => [20, 7, sub { my $n = 0; gathered(sub { for ([2, 2], [11, 2], [2, 11], [11, 11]) { my @at = @$_; dropped(.3 + $n++ * .5, sub { container(@at) }) } }) }],
    windows => [20, 7, sub { box(2.5, 2.5, 0, 15, 15, .6, 'tile'); screen(4, 8, .6, 12, 9, sub { my $at = shift; my $pane = sub { my ($x, $y, $w, $h, $fill) = @_; face($fill, '', $at->($x, $y), $at->($x + $w, $y), $at->($x + $w, $y + $h), $at->($x, $y + $h)) }; $pane->(1.6, 2.6, 6, 4.6, '#8a8a8a'); $pane->(3.6, 1.4, 6.6, 4.8, $color{ink}); $pane->(3.6, 5.2, 6.6, 1, $color{accent}) }) }],
);
sub scene { my ($name, $x, $y, $wide) = @_; my ($size, undef, $draw) = @{ $SCENE{$name} }; place($x, $y, sprintf('%.3f', $wide / ($size * 17.32)), sub { island($size, $size) unless $name =~ /^(?:exams|problems|books)$/; $draw->() }) }
sub guide_panel { my ($name, $small, $w, $h, $scene, $draw) = @_; panel("guide/$name", $small, $w, $h, $SCENE{$scene}[1], $draw) }

# The cover of a page.
sub page_cover { my ($page, $small) = @_; my ($w, $h) = $small ? (720, 860) : (1200, 420);
    guide_panel("cover-$page", $small, $w, $h, $page, sub { frame(0, 0, $w, $h); my $eyebrow = join ' ', words('guide.name');
        if ($small) { text(360, 80, 34, $eyebrow, fill => $color{mark}, bold => 1, anchor => 'middle'); heading("guide.$page", 360, 168, 80, 32, anchor => 'middle'); return scene($page, 360, 486, 500) }
        text(56, 80, 28, $eyebrow, fill => $color{mark}, bold => 1); heading("guide.$page", 54, 166, 78, 28); scene($page, 912, 104, 460) }) }
# A card that leads to a place: two of them in a row, or three.
sub card { my ($name, $scene, $third) = @_; my @title = words("card.$name"); my @text = words("card.$name.text"); my ($w, $h) = $third ? (386, @text ? 400 : 370) : (592, 280);
    guide_panel("card-$name", 0, $w, $h, $scene, sub { frame(0, 0, $w, $h);
        if ($third) { scene($scene, 193, 62, 236); my $y = 294; lines(193, $y, 32, 36, \@title, bold => 1, anchor => 'middle'); return lines(193, $y + @title * 36 + 6, 23, 30, \@text, fill => $color{soft}, anchor => 'middle') }
        scene($scene, 438, 74, 250); my $tall = @title * 42 + @text * 31; my $y = ($h - $tall) / 2 + 28; lines(36, $y, 38, 42, \@title, bold => 1, tight => 0); lines(36, $y + $#title * 42 + 44, 23, 31, \@text, fill => $color{soft}) }) }
# Scenes in a row, each one with what it says. On a phone, one under the other.
sub row { my ($name, $seconds, $size, @draw) = @_; my $n = @draw; for my $small (0, 1) { my $w = $small ? 720 : (1200 - 21 * ($n - 1)) / $n; my $h = $small ? 660 : 520;
    panel("guide/$name", $small, $small ? (720, $n * ($h + 20) - 20) : (1200, $h), $seconds, sub { for my $i (0 .. $#draw) { put '<g transform="translate(', $small ? '0 ' . $i * ($h + 20) : $i * ($w + 21) . ' 0', ')">', inside(sub { frame(0, 0, $w, $h);
        heading("$name.$i", $small ? 44 : 30, $small ? 92 : 68, $small ? 54 : 38, $small ? 29 : 23); my $scale = ($small ? 450 : $n == 2 ? 390 : 310) / ($size * 17.32); place($w / 2, sprintf('%.1f', $h - 44 - $size * 10 * $scale), sprintf('%.3f', $scale), sub { island($size, $size); $draw[$i]->() }) }), '</g>' } }) } }

# What each way of stopping is about: what was running, the machine with its disk, and what you did on the disk.
my $AWAY = sub { my $draw = shift; group(motion('0%,' . moment(1.8) . '{opacity:1}' . moment(2) . ',' . moment(4.4) . '{opacity:0}' . moment(4.6) . ',100%{opacity:1}'), $draw) };
sub paused { box(2.5, 2.5, 0, 15, 15, .6, 'tile'); screen(4, 8, .6, 12, 9, sub { my $at = shift; $AWAY->(sub { stroke($color{ink}, 3, $at->(1.4, 7.4), $at->(8.6, 7.4)); stroke('#8a8a8a', 3, $at->(1.4, 5.8), $at->(6.6, 5.8)); stroke($color{mark}, 3, $at->(1.4, 4.2), $at->(9.6, 4.2)); put '<g class="blink">', inside(sub { stroke($color{ink}, 3, $at->(1.4, 2.6), $at->(2.4, 2.6)) }), '</g>' }) }) }
sub shut { box(2.5, 2.5, 0, 15, 15, .6, 'tile'); server(10.5, 4.5, .6, 4, 'dark', 0); $AWAY->(sub { server(10.5, 4.5, .6, 4) }); disk(7, 13, .6, 3, sub { $_[0]->() }) }
sub again_from_zero { box(3, 3, 0, 14, 14, .6, 'tile'); disk(10, 10, .6, 5, sub { my $did = shift; dropped(.4, sub { group(motion('0%,' . moment(3) . '{transform:none;opacity:1}' . moment(3.8) . ',100%{transform:translateY(-56px);opacity:0}', 'opacity:0'), $did) }) }) }
# Who is left without internet: the machines, or the whole computer.
sub cutoff { my $whole = shift; sub { my $wire = sub { my ($cut, @way) = @_; stroke('#0b0b0b', 7, @way); stroke('#5a5a5a', 3, @way); my $live = sub { stroke($color{accent}, 3, @way) }; $cut ? group(motion('0%,' . moment(1.8) . '{opacity:1}' . moment(2) . ',' . ending(0, 1), 'opacity:0'), $live) : $live->();
        if ($cut) { my @at = map { ($way[0][$_] + $way[1][$_]) / 2 } 0, 1; appear(2, sub { for my $up (1, -1) { stroke($color{ink}, 6, [$at[0] - .7, $at[1] + .7, .1 - $up * .9], [$at[0] + .7, $at[1] - .7, .1 + $up * .9]) } }) } };
    $wire->($whole, [11.4, 14.5, 0], [11.4, 22, 0]); $wire->(1, [14.5, 8, 0], [22, 8, 0]); box(1.5, 1.5, 0, 13, 13, .6, 'tile'); machine(22, 4.5, 4)->[4]->(); desk(3, 22)->[4]->(); cloud(.5, 2) } }
# A number that the text explains.
sub mark { my ($n, @at) = @_; my ($x, $y) = spot(@at); put sprintf '<circle cx="%.1f" cy="%.1f" r="21" fill="%s" stroke="#ffffff" stroke-width="3"/>', $x, $y, $color{accent}; text(sprintf('%.1f', $x), sprintf('%.1f', $y + 8), 24, $n, bold => 1, anchor => 'middle', fill => $color{'on-accent'}) }
# Whoever learns goes in through the network of the lab. The application looks from outside of it.
sub how { my $small = shift; my ($w, $h) = $small ? (720, 520) : (1200, 540); frame(0, 0, $w, $h); place($small ? (270, 60, .86) : (508, 60, 1.05), sub { island(52, 30);
    my $looks = sub { put '<path class="looks" d="M', path(@_), '" fill="none" stroke="#9a9a9a" stroke-width="4" stroke-dasharray="3 9" stroke-linecap="round"/>' }; push @rules, '@keyframes looks{to{stroke-dashoffset:-48}}.looks{animation:looks 2s linear infinite}';
    $looks->([13, 8, 0], [27, 8, 0]); cable(.4, [9, 21, 0], [27, 21, 0]);
    stand([3, 3, 10, 10, sub { box(3, 3, 0, 10, 10, .7, 'tile'); anvil(8, 8, .7, 1.75) }], desk(3, 18),
        [23, 3, 26, 24, sub { box(23, 3, 0, 26, 24, .7, 'tile'); cable(1.7, [23, 21, .7], [41, 21, .7], [41, 9, .7]); $looks->([23.6, 8, .7], [28, 8, .7]); stroke($color{accent}, 5, [23, 3, .7], [49, 3, .7], [49, 27, .7], [23, 27, .7], [23, 3, .7]);
            place(0, -7, 1, sub { stand(map { my ($x, $y, $n) = @$_; [$x, $y, 7, 7, sub { box($x, $y, 0, 7, 7, .6, 'dark'); server($x + 1, $y + 1, .6, $n) }] } [27, 5, 4], [38, 5, 3], [27, 17, 3]) }) }]);
    mark(1, 8, 27, 0); mark(2, 49, 27, .7); mark(3, 13, 3, 4) }) }
sub guide { page_cover($_, 0), page_cover($_, 1) for qw(guide install start prepare labs remote exams problems);
    card($_, $_) for qw(install start prepare labs remote exams problems create); card(@$_) for ['windows', 'windows'], ['linux', 'screen'], ['proxmox', 'server'], ['cisco', 'network'], ['oracle', 'cloud'], ['aws', 'account'];
    card(@$_, 1) for ['hyperv', 'windows'], ['kvm', 'screen'], ['containers', 'containers'], ['opening', 'screen'], ['starting', 'machine'], ['doing', 'create'], ['image', 'disc'], ['server', 'away'], ['data', 'disk'];
    row('stop', 7, 20, \&paused, \&shut, \&again_from_zero); row('cutoff', 7, 32, cutoff(0), cutoff(1));
    panel('guide/how-labs-work', $_, $_ ? (720, 520) : (1200, 540), 6, \&how) for 0, 1 }

for my $language ('en', 'es') { $LANGUAGE = $language;
    %words = map { /^(\S+) = (.*)$/ ? ($1, $2) : () } split /\r?\n/, slurp("docs/presentation/words.$language.txt");
    %locale = slurp("web/locales/$language.json") =~ /"([\w.-]+)":\s*"((?:[^"\\]|\\.)*)"/g;
    mkdir "$root/docs/images/guide"; guide();
    cover_panel("hero", 7, \&forge, $_), cover_panel("standard", 7, \&course, $_), cover_panel("catalog", 9, \&shelf, $_), panel("learn", $_, $_ ? (720, 780) : (1200, 400), 8, \&learn), panel("practice", $_, $_ ? (720, 1420) : (1200, 740), 20, \&practice), panel("again", $_, $_ ? (720, 2320) : (1200, 690), 9, \&again),
        panel("places", $_, $_ ? (720, 1330) : (1200, 650), 7.2, \&places), panel("create", $_, $_ ? (720, 1210) : (1200, 640), 15, \&create) for 0, 1;
}
