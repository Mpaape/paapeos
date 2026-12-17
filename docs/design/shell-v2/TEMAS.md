# Temas do paapeOS: formato 1

Um tema é um documento JSON, não código. Claro, Escuro e Cyberpunk são três desses documentos, embutidos e somente leitura: editar um deles cria uma cópia. O protótipo (`index.html`) e o produto em Rust usam o mesmo formato. A implementação de referência está em `fontes-e-testes.tar.gz`, em `parts/temas.js` (não depende da página).

## Campos

Só `formato`, `versao`, `nome` e `base` são obrigatórios. O que faltar vem do tema embutido da mesma base (Claro para `clara`, Escuro para `escura`), salvo o que a tabela disser.

| Campo | Tipo e faixa | Se faltar | O que faz |
|---|---|---|---|
| `formato` | `"paapeos.tema"` | erro | Diz que o arquivo é um tema |
| `versao` | inteiro, `1` | erro | Versão do formato. Maior que a conhecida: recusa com "versão mais nova" |
| `nome` | texto, 1 a 24 caracteres depois de limpo | erro | Nome mostrado. Controles e marcas de direção viram espaço; espaços repetidos viram um |
| `base` | `"clara"` ou `"escura"` | erro | Sombras, realces e a variante do papel de parede |
| `cores.*` | `"#rrggbb"`, 6 dígitos | padrão da base | Ver abaixo |
| `transparencia` | número, 0 a 100 | 50 | Vidro: 0 é opaco, 100 é o mais transparente |
| `cantos` | número, 0 a 150 | 100 | Porcentagem do raio normal: 0 é reto |
| `brilho.forca` | número, 0 a 100 | 0 | Fio de luz na borda do vidro e halo em volta. 0 desliga |
| `brilho.cor`, `brilho.cor2` | `"#rrggbb"` | `cores.destaqueBrilho`, `cores.destaque` | As duas cores do brilho |
| `movimento` | `"mola"`, `"suave"`, `"glitch"`, `"nenhum"` | `"mola"` | Como as coisas abrem e fecham. `glitch` é um tranco único de até 0,3 s |
| `papel` | objeto | Maré | Ver abaixo |

Números com casas decimais são arredondados. Se o sistema pede menos movimento, vale `nenhum`, seja qual for o tema.

### Cores

| Campo | Onde aparece |
|---|---|
| `destaque` | Botão principal, controles ligados, marca do que está escolhido |
| `sobreDestaque` | Texto e ícone em cima do destaque |
| `destaqueTexto` | Links |
| `destaqueBrilho` | Realce de seleção, ponto de aviso novo |
| `superficie` | Cor do vidro: janelas, dock, balões, cortina |
| `fundo` | Fundo opaco dos apps no celular |
| `texto`, `textoSecundario` | Texto sobre vidro e sobre o fundo |
| `textoNoPapel` | Barra e nomes direto sobre o papel de parede |
| `atencao` | Selo e indicador de atenção |
| `foco` | Contorno de foco do teclado |

Os ícones dos apps nunca são recoloridos. O tema muda só a moldura (cantos, brilho) e o entorno.

### Papel de parede

| `tipo` | Campos | Observação |
|---|---|---|
| `"embutido"` | `nome`: `"mare"`, `"duna"`, `"bruma"`, `"cidade"`, `"horizonte"`, `"circuito"`, `"vidraca"`, `"orbita"` | Cada um tem variante clara e escura, conforme a `base` |
| `"degrade"` | `cores`: 2 ou 3 cores; `angulo`: 0 a 360 (padrão 180) | |
| `"imagem"` | `cores`: 2 ou 3 cores; `ref`: só interno | A imagem mora no aparelho. `cores` é o degradê mostrado quando ela não existe |

Todos aceitam `veu`, de 0 a 80 (padrão 0): uma camada lisa por cima, branca na base clara e preta na escura, para os nomes ficarem legíveis.

`ref` (`[a-z0-9]{1,16}`) aponta para a imagem guardada naquele aparelho. Ela é retirada na exportação e ignorada na importação: um tema exportado não leva a foto de ninguém.

## Segurança: tema importado não é confiável

1. Recuse textos com mais de 32.768 caracteres e JSON inválido.
2. Monte um objeto novo só com os campos conhecidos, lendo apenas propriedades próprias (nunca `__proto__`). Campo desconhecido é descartado, não guardado.
3. Campo conhecido com valor ruim recusa o documento inteiro, com uma frase que diz qual campo. Não corrija em silêncio.
4. Cor é só `^#[0-9a-fA-F]{6}$`. Nome de cor, `var()`, `url()`, `rgb()` e cor de 3 dígitos são recusados.
5. Número é número JSON finito dentro da faixa. Texto com número dentro é recusado.
6. Não existe campo de CSS, HTML, fonte ou endereço, e não deve passar a existir.
7. O nome é mostrado sempre como texto, nunca como marcação.
8. O que está guardado no aparelho passa pelo mesmo validador ao abrir.
9. Imagem do aparelho: só PNG, JPEG, WebP e AVIF, sempre redesenhada em JPEG de até 1920 px. SVG não entra.

## Do documento para a tela

Com `t = transparencia / 100` e `x = max(0, t - 0,5) * 200` (em %):

| Resultado | Conta |
|---|---|
| Opacidade dos painéis | `1 - 0,38 t` |
| Opacidade da janela ativa | `min(1, 1 - 0,38 t + 0,08)` |
| Opacidade do dock | `0,72 - 0,52 t` |
| Desfoque | `6 + 44 t` px |
| Texto secundário mostrado | mistura de `x`% de `texto` em `textoSecundario` |
| Link mostrado | mistura de `min(100, 22 + x)`% de `texto` em `destaqueTexto` |
| Raio | raio normal × `cantos / 100`. Círculos não mudam |

Quanto mais transparente o vidro, mais o texto secundário se aproxima do texto principal: é o que segura o contraste.

## Contraste

O editor mede pela conta da WCAG 2 e pede 4,5:1 em cinco pares:

| Par | Fundo considerado |
|---|---|
| `texto`, `textoSecundario`, `destaqueTexto` | `fundo`; vidro sobre um app todo escuro (`#14171b`) e todo claro (`#f1f3f4`); vidro sobre o papel de parede |
| `sobreDestaque` | `destaque` |
| `textoNoPapel` | papel de parede já com o véu, na faixa da barra e na faixa dos nomes |

No papel de parede vale o percentil 5 das amostras, não o pior ponto: uma janela acesa de um pixel não reprova o tema.

"Corrigir" muda o mínimo, nesta ordem: a claridade da própria cor, mantendo o matiz; se nenhuma claridade resolve, diminui a transparência ou aumenta o véu, de 5 em 5; se vidro e fundo são incompatíveis entre si, aproxima `fundo` de `superficie`. O aviso usa preto ou branco, o que contrastar mais, para ser lido mesmo num tema ilegível.

A conta não inclui o desfoque nem o reforço de saturação do vidro. Os embutidos foram medidos também nos pixels da tela.

## Onde fica guardado (protótipo)

| Chave em `localStorage` | Conteúdo |
|---|---|
| `paapeos.aparencia` | `{ v: 1, tema, auto: {clara, escura}, ult: {clara, escura}, n, temas: [{id, doc}] }` |
| `paapeos.imagem.<ref>` | JPEG em `data:` |

`tema` é `"auto"` ou um id. No automático, `auto` diz qual tema vale de dia e qual vale de noite. `ult` guarda o último tema usado de cada base, para "Tema escuro" ligar e desligar sem perder a escolha. Ids próprios são `t1`, `t2`...; `claro`, `escuro`, `cyberpunk`, `synthwave`, `cyberdream`, `tokyonight` e `fluoromachine` são reservados. O limite é de 30 temas próprios.

## Temas neon que já vêm prontos

Só as cores vieram de temas livres para terminal e editor; papéis de parede, molduras e o resto são próprios.

| Tema | Paleta de | Licença | Papel |
|---|---|---|---|
| Cyberpunk | própria | - | Cidade |
| Synthwave | Synthwave '84 | MIT | Horizonte |
| Cyberdream | Cyberdream | MIT | Circuito |
| Tokyo Night | Tokyo Night | Apache-2.0 | Vidraça |
| Fluoromachine | Fluoromachine | MIT | Órbita |

Transparência tem quatro pontos prontos em Ajustes (Opaco 0, Fosco 35, Vidro 65, Cristal 95) e um ajuste fino de 0 a 100. No documento é sempre o mesmo campo, `transparencia`.

## Exemplos

O menor tema válido:

```json
{ "formato": "paapeos.tema", "versao": 1, "nome": "Mínimo", "base": "escura" }
```

Completo, com todos os campos (é o Cyberpunk embutido):

```json
{
  "formato": "paapeos.tema",
  "versao": 1,
  "nome": "Cyberpunk",
  "base": "escura",
  "cores": {
    "destaque": "#ff2f92",
    "sobreDestaque": "#16000c",
    "destaqueTexto": "#5cf2ff",
    "destaqueBrilho": "#27e3ff",
    "superficie": "#0c0a1c",
    "fundo": "#08070f",
    "texto": "#f0f4ff",
    "textoSecundario": "#b4bfe6",
    "textoNoPapel": "#f6fbff",
    "atencao": "#ffb52e",
    "foco": "#c6ff3d"
  },
  "transparencia": 45,
  "cantos": 40,
  "brilho": {
    "forca": 70,
    "cor": "#ff2f92",
    "cor2": "#27e3ff"
  },
  "movimento": "glitch",
  "papel": {
    "tipo": "embutido",
    "nome": "cidade",
    "veu": 0
  }
}
```

Papel em degradê:

```json
"papel": { "tipo": "degrade", "angulo": 165, "cores": ["#eef4d8", "#cfe6c3", "#9fcbb0"], "veu": 0 }
```
