#!/bin/sh
# Regras do projeto que dá para conferir por máquina. Falha na primeira quebrada.
set -eu
cd "$(dirname "$0")/.."

fail() {
  echo "regra quebrada: $1" >&2
  exit 1
}

# Quem roda o script empresta os nomes proibidos, para eles não ficarem escritos aqui.
names=$(
  {
    id -un
    id -F 2>/dev/null || true
    hostname -s
    scutil --get ComputerName 2>/dev/null || true
  } | awk 'length($0) >= 4' | sort -u
)
personal='/[U]sers/[A-Za-z0-9]|/[h]ome/[a-z]|[A-Za-z]:\\+[U]sers\\+[A-Za-z0-9]'

# Arquivos: os do Git e os novos que ainda vão entrar.
files=$(mktemp /private/tmp/rewindeck-XXXXXX)
trap 'rm "$files"' EXIT
git ls-files -z --cached --others --exclude-standard > "$files"
if xargs -0 grep -nE "$personal" < "$files"; then fail "caminho de usuário em arquivo"; fi
echo "$names" | while read -r name; do
  if xargs -0 grep -nwiF -e "$name" < "$files"; then fail "nome de pessoa ou de máquina em arquivo"; fi
done

# Histórico: mensagens e autores.
if git log --format=%B | grep -nE "$personal|[C]o-Authored-By|[G]enerated with"; then fail "caminho ou assinatura em mensagem de commit"; fi
echo "$names" | while read -r name; do
  if git log --format=%B | grep -nwiF -e "$name"; then fail "nome de pessoa ou de máquina em mensagem de commit"; fi
done
if git log --format=%ae%n%ce | grep -v '@users\.noreply\.github\.com$'; then fail "e-mail de verdade em commit"; fi

# Rede só em dois lugares: o driver da NVIDIA, em crates/driver, e o curl do sistema, em crates/update.
network='^(async-std|attohttpc|curl|curl-sys|h2|hyper|hyper-util|isahc|mio|minreq|native-tls|openssl|openssl-sys|quinn|reqwest|rustls|schannel|smol|socket2|surf|tokio|tungstenite|ureq|webbrowser|websocket)$'
for target in x86_64-pc-windows-msvc aarch64-apple-darwin; do
  tree=$(cargo tree --locked --workspace --edges normal,build --target "$target" --prefix none --format '{p}')
  if echo "$tree" | cut -d ' ' -f 1 | sort -u | grep -E "$network"; then fail "crate de rede em $target"; fi
done
if grep -rnE --exclude-dir=driver 'std::net|TcpStream|UdpSocket|Win32_Networking|WinHttp|WinInet' crates; then fail "rede chamada no código"; fi

echo "regras: ok"
