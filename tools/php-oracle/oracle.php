<?php
// Differential-testing oracle: runs expressions through the real Symfony
// ExpressionLanguage and prints tagged JSON results.
//
//   php tools/php-oracle/oracle.php <path-to-symfony/expression-language> < cases.json > expected.json
//
// cases.json: [{"expr": "a + b", "values": {"a": {"t":"int","v":1}, ...}}, ...]

namespace Psr\Cache { interface CacheItemPoolInterface {} }
namespace Symfony\Contracts\Service { interface ResetInterface { public function reset(); } }
namespace Symfony\Component\Cache\Adapter {
    class ArrayAdapter implements \Psr\Cache\CacheItemPoolInterface {
        public function getItem($key) { return new class { public function get() { return null; } public function set($v) {} }; }
        public function save($item) {}
    }
}
namespace {
    function trigger_deprecation(...$a) {}
    $root = $argv[1];
    spl_autoload_register(function ($class) use ($root) {
        $prefix = 'Symfony\\Component\\ExpressionLanguage\\';
        if (str_starts_with($class, $prefix)) {
            $f = $root.'/'.str_replace('\\', '/', substr($class, strlen($prefix))).'.php';
            if (is_file($f)) require $f;
        }
    });

    // PHP appends the machine-specific call site to some TypeErrors: drop it so fixtures are reproducible
    function norm(string $m): string { return preg_replace('/, called in .* on line \d+$/', '', $m); }

    function dec($j) {
        switch ($j['t']) {
            case 'null': return null;
            case 'bool': return $j['v'];
            case 'int': return (int) $j['v'];
            case 'float': return (float) $j['v'];
            case 'string': return $j['v'];
            case 'array': $r = []; foreach ($j['v'] as [$k, $v]) { $r[dec($k)] = dec($v); } return $r;
        }
    }
    function enc($v) {
        if (null === $v) return ['t' => 'null'];
        if (is_bool($v)) return ['t' => 'bool', 'v' => $v];
        if (is_int($v)) return ['t' => 'int', 'v' => $v];
        if (is_float($v)) return ['t' => 'float', 'v' => is_nan($v) ? 'NAN' : (is_infinite($v) ? ($v > 0 ? 'INF' : '-INF') : var_export($v, true))];
        if (is_string($v)) return ['t' => 'string', 'v' => $v];
        if (is_array($v)) { $o = []; foreach ($v as $k => $x) { $o[] = [enc($k), enc($x)]; } return ['t' => 'array', 'v' => $o]; }
        return ['t' => 'object', 'v' => get_debug_type($v)];
    }

    $cases = json_decode(stream_get_contents(STDIN), true, 512, JSON_THROW_ON_ERROR);
    $out = [];
    foreach ($cases as $c) {
        $el = new \Symfony\Component\ExpressionLanguage\ExpressionLanguage();
        $values = [];
        foreach ($c['values'] ?? [] as $name => $v) $values[$name] = dec($v);
        $r = ['expr' => $c['expr'], 'values' => $c['values'] ?? new \stdClass];
        set_error_handler(fn () => true);
        try {
            $r['result'] = enc($el->evaluate($c['expr'], $values));
        } catch (\Throwable $e) {
            $r['error'] = ['class' => (new \ReflectionClass($e))->getShortName(), 'message' => norm($e->getMessage())];
        }
        if (!empty($c['evalOnly'])) { restore_error_handler(); $out[] = $r; continue; }
        try {
            $r['compiled'] = $el->compile($c['expr'], array_keys($values));
            $r['dump'] = $el->parse($c['expr'], array_keys($values))->getNodes()->dump();
        } catch (\Throwable $e) {
            $r['compile_error'] = ['class' => (new \ReflectionClass($e))->getShortName(), 'message' => norm($e->getMessage())];
        }
        restore_error_handler();
        $out[] = $r;
    }
    echo json_encode($out, JSON_UNESCAPED_SLASHES | JSON_UNESCAPED_UNICODE | JSON_INVALID_UTF8_SUBSTITUTE | JSON_PRESERVE_ZERO_FRACTION), "\n";
}
