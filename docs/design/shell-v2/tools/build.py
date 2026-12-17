# Monta o index.html único: estilo + corpo + script, com os 17 logotipos reais embutidos em data URI.
import base64, json, os, re, sys
S = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
rd = lambda n: open(os.path.join(S, 'parts', n), encoding='utf-8').read()
names = ['plex', 'seerr', 'kavita', 'sonarr', 'radarr', 'prowlarr', 'bazarr', 'qbittorrent', 'vaultwarden', 'forgejo', 'hermes', 'longhorn', 'traefik', 'grafana', 'prometheus', 'alertmanager', 'gatus']
src = {'traefik': 'traefik-proxy'}
icons = {}
for n in names:
    svg = open(os.path.join(S, 'icons', src.get(n, n) + '.svg'), encoding='utf-8').read()
    svg = re.sub(r'<\?xml[^>]*\?>', '', svg)
    svg = re.sub(r'<!--.*?-->', '', svg, flags=re.S).strip()
    if n == 'plex':  # o fundo escuro do arquivo vira o próprio ladrilho
        svg = svg.replace('<rect width="512" height="512" fill="#282a2d" rx="15%"/>', ''); assert 'rect' not in svg
    if n == 'alertmanager' and 'viewBox' not in svg:
        svg = svg.replace('width="115.333" height="114"', 'viewBox="0 0 115.333 114"'); assert 'viewBox' in svg
    if n == 'hermes':
        svg = svg.replace('fill="currentColor"', 'fill="#14181c"', 1).replace('height="1em"', '').replace('width="1em"', '').replace('style="flex:none;line-height:1"', '')
    svg = re.sub(r'>\s+<', '><', svg)
    icons[n] = 'data:image/svg+xml;base64,' + base64.b64encode(svg.encode('utf-8')).decode('ascii')
js = (rd('temas.js').replace('/*CIDADE*/', rd('cidade.js') + rd('fundos.js')) + rd('app.js')).replace('/*ICONS*/{}', json.dumps(icons, ensure_ascii=False))
html = ('<!DOCTYPE html>\n<html lang="pt-BR">\n<head>\n<meta charset="utf-8">\n<meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover">\n'
        '<meta name="color-scheme" content="light dark">\n<title>paapeOS</title>\n'
        '<!-- paapeOS shell v2: protótipo navegável em arquivo único. Nada é carregado de fora: ícones e papéis de parede estão embutidos. -->\n'
        '<style>\n' + rd('style.css') + '</style>\n</head>\n<body>\n' + rd('body.html') + '<script>\n(function(){\n' + js + '})();\n</script>\n</body>\n</html>\n')
out = sys.argv[1] if len(sys.argv) > 1 else os.path.join(S, 'index.html')
open(out, 'w', encoding='utf-8').write(html)
ext = re.findall(r'(?:src|href)=["\'](https?:[^"\']+)', html) + re.findall(r'url\(["\']?(https?:[^)"\']+)', html)
print('ok', out, len(html), 'bytes;', len(icons), 'icones; refs externas:', ext)
