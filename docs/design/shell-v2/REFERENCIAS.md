# Referências do shell v2

A regra do dono: **inspirar, não clonar**. O paapeOS toma emprestados materiais, profundidade e padrões de navegação das versões atuais do macOS (desktop) e do Android (celular), e mantém identidade própria.

Pesquisa refeita em 2026-12-16, nesta revisão, agora com fonte primária onde ela existe. Cada item abaixo diz de onde veio.

## Versões atuais

| Sistema | Versão atual | Fonte | De onde vem a linguagem visual |
|---|---|---|---|
| macOS | macOS 27 "Golden Gate" | primária: `apple.com/os/macos/`, lida hoje | "Liquid Glass", introduzido no macOS 26 Tahoe (2025) e refinado no 27 |
| Android | Android 17, estável desde 16 de junho de 2026 | primária: blog Android Developers, "Android 17", de 16/06/2026, lido hoje | Material 3 Expressive, que chegou com o Android 16 QPR1 (2025) |

Não conferi a data exata de lançamento do macOS 27: a página da Apple não traz e a imprensa fala em setembro de 2026.

## O que cada fonte diz

**macOS 27, página da Apple (primária)**
- "Design mais refinado, com Liquid Glass aprimorado": mais legibilidade e contraste, refração mais uniforme.
- Um controle deslizante leva o vidro "de ultraclaro a totalmente tintado".
- Formas de janela atualizadas; barras laterais de ponta a ponta; ícones da barra de menu atualizados.
- A página não fala do Dock nem da Central de Controle.

**macOS 27, imprensa (9to5Mac de 22/09/2026, lido hoje; MacRumors, só pelo resumo da busca)**
- O controle fica em Ajustes do Sistema > Aparência, tem três marcas (claro, médio, opaco) e começa no médio. Um controle só vale para Dock, barras laterais, barras de ferramentas e moldura das janelas.
- Janela ativa mais fácil de distinguir (opacidade, sombra, barra lateral); cantos uniformes e mais fechados; ícones da barra lateral voltam a ter cor. Este item vem da MacRumors e eu não abri a matéria.

**macOS 26 Tahoe (conhecimento geral, não reconferido hoje)**
- Liquid Glass; barra de menu transparente; Dock de vidro; ícones em camadas com modos claro, escuro, tintado e transparente; Spotlight com ações; Central de Controle personalizável.

**Android 17, blog oficial (primária)**
- Versão estável liberada em 16/06/2026 para a maioria dos Pixel suportados.
- Mudanças de sistema citadas: bolhas para qualquer app, barra de bolhas em telas grandes, layout adaptável obrigatório em telas largas.
- O texto **não fala** de cortina de notificações, ajustes rápidos, desfoque nem Material 3 Expressive.

**Android 17, imprensa e vazamentos (não confirmados em nota oficial)**
- Cortina separada: um ajuste "Notificações e Ajustes rápidos" com a opção "Separado", em que puxar de um canto do alto abre os avisos e do outro abre os ajustes rápidos; o modo combinado continua como opção. As fontes divergem sobre ser obrigatório ou não (9to5Google de 13/01/2026 e outras, só pelo resumo da busca; a Android Authority recusou a leitura, erro 403).
- Android 17 QPR2, previsto para dezembro de 2026 e ainda em beta em agosto: editor de layout dos ajustes rápidos, que reordena brilho, blocos e tocador (9to5Google de 14/08/2026, lido hoje).

**Android 16 e Material 3 Expressive (conhecimento geral mais resumo da busca)**
- Movimento com mola, biblioteca de formas, tipografia enfatizada, cor dinâmica.
- Desfoque na cortina e nos ajustes rápidos; blocos de ajuste redimensionáveis; bloco ligado preenchido na cor de destaque e com forma diferente do desligado.

## Traços que o paapeOS tomou emprestados

**Desktop (do macOS)**
- Barra de sistema fina e transparente, direto sobre o papel de parede.
- Dock flutuante de vidro, só com ícones; o nome aparece ao passar o mouse e no foco, e o ícone cresce junto com os vizinhos. Ponto sob o ícone do app aberto.
- Stacks no dock, à direita do separador: o grupo tem um ícone só e abre para cima, num balão de vidro ancorado nela. Barra e dock continuam à vista.
- "Todos os apps" em grade, com campo de busca.
- Busca central em paleta, com apps, títulos e ações executáveis. A dica aparece só na linha escolhida.
- Janelas de verdade: arrastáveis, várias ao mesmo tempo, com foco e ordem. A ativa é mais opaca e tem sombra maior. Minimizar recolhe para o dock. A janela nasce do ícone clicado.
- Barra de título e controles de vidro, com brilho especular no lugar de linha de contorno. Cantos uniformes.
- Ajustes com barra lateral de ponta a ponta e ícones coloridos por seção.
- Ícones em ladrilho arredondado, em camadas, com brilho e sombra.
- **Transparência** em Ajustes > Aparência: um controle deslizante só, que muda dock, janelas, balões e cortina ao vivo.

**Celular (do Android)**
- Páginas de ícones que deslizam para o lado (scroll-snap), com indicador de página em pílula.
- Dock fixo. Gaveta de todos os apps subindo de baixo, por toque ou puxando a tela para cima.
- Cortina com desfoque e **separada**: Avisos de um lado, Controles do outro. Puxar do alto pelo lado esquerdo abre Avisos; pelo direito, Controles.
- Controles em 4 blocos com ícone; o bloco ligado fica preenchido na cor de destaque e muda de forma.
- Botões em pílula, títulos grandes e enfatizados, movimento com mola.
- Gesto de voltar pela borda esquerda.
- Quando algo abre por cima, a tela inicial recua (desfoca e esmaece), e barra e dock ficam.

## O que não foi copiado, de propósito

- Nenhum logotipo, papel de parede, ícone de sistema ou fonte da Apple ou do Google. A fonte é a pilha do sistema (`-apple-system`, `Segoe UI`, `Roboto`, `system-ui`), nada embutido.
- Nenhum nome deles na interface: é "Todos os apps", "Buscar", "Avisos", "Controles", "Ajustes".
- Sem semáforo vermelho, amarelo e verde nas janelas: dois botões neutros de vidro, fechar e minimizar.
- Sem menu global de aplicativo na barra.
- Sem cor extraída do papel de parede: são seis cores de destaque fixas (Maré, Coral, Âmbar, Violeta, Azul, Grafite).
- Sem pasta 2×2 nem campo de busca sob o dock no celular, que é o desenho do launcher do Pixel. A busca é um ícone do dock e o gesto de puxar a tela para baixo.
- Sem widgets na tela inicial.
- O editor de blocos do Android (redimensionar e reordenar) não foi trazido: os Controles são quatro blocos fixos, para não virar mais uma tela de configuração.

## Identidade própria

- Marca: monograma "p".
- Cor padrão Maré (verde-água) e papéis de parede próprios, gerados dentro do arquivo: Maré, Duna, Bruma, Cidade, Horizonte, Circuito, Vidraça e Órbita.
- Cada grupo é **um ícone só**, com o símbolo do assunto. A pilha inclinada de logotipos saiu: ficava bagunçada.
- Apps nativos com ícone próprio, uma cor para cada um.
- Indicador único de saúde na barra, com três formas. A frase só aparece ao tocar nele e some em 4 segundos.
- Problema num app aparece como um selo âmbar no ícone, e mais nada.

## Limite desta conferência

- O que está marcado como "primária" eu li hoje na página oficial. O que está como "imprensa" ou "vazamento" pode mudar ou estar errado.
- Não vi os dois sistemas rodando: a comparação visual é com descrições e com o que já era conhecido das versões de 2025.

## Fontes

Primárias, lidas hoje:
- https://www.apple.com/os/macos/
- https://developer.android.com/about/versions/17
- http://android-developers.googleblog.com/2026/06/Android-17.html

Imprensa, lidas hoje:
- https://9to5mac.com/2026/09/22/macos-27-gives-you-more-control-over-liquid-glass/
- https://9to5google.com/2026/08/14/customize-pixel-quick-settings/

Imprensa, só pelo resumo da busca de hoje (não abertas):
- https://macrumors.com/2026/06/09/macos-golden-gate-liquid-glass/
- https://macrumors.com/2026/06/08/apple-announces-liquid-glass-improvements
- https://9to5google.com/2026/01/13/android-notifications-quick-settings-split/
- https://9to5google.com/2026/06/16/google-android-17-pixel-launch/
- https://www.androidauthority.com/android-17-quick-settings-notifications-shade-split-wifi-mobile-data-toggles-leak-3632251 (recusou a leitura, erro 403)

Usadas na etapa anterior (2026-12-15), não reabertas hoje:
- https://9to5mac.com/2026/09/14/macos-27-golden-gate-now-available-here-is-everything-new/
- https://www.macrumors.com/2025/06/18/macos-tahoe-26-hands-on/
- https://www.androidauthority.com/android-17-features-3561251/
