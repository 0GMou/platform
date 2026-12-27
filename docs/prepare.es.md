# Preparar tu equipo

[English](prepare.md) · [Guía](README.es.md)

Los laboratorios se hacen con lo que tu equipo ya sabe usar. Busca tu caso:

| Tienes | Usa | Necesitas |
| --- | --- | --- |
| Windows Pro, Enterprise o Education | [Hyper-V](#hyper-v) | Activarlo una vez |
| Windows Home | [Contenedores](#contenedores), o [un servidor o la nube](remote.es.md) | Podman o Docker. Esta edición no tiene Hyper-V |
| Linux de 64 bits (x86-64) | [KVM](#kvm) | QEMU 7.2 o posterior, su firmware UEFI y OpenSSH |

La virtualización del procesador tiene que estar activada en la BIOS. Los equipos de red de Cisco van aparte, en [Servidores y nube](remote.es.md#cisco-modeling-labs).

## Hyper-V

**Con un botón.** Cuando un laboratorio lo necesita, la aplicación ofrece **Preparar Hyper-V**. Acepta el permiso de Windows y haz lo que te pida al terminar: cerrar la sesión o reiniciar.

**A mano.** En PowerShell, **como administrador**:

1. Activa Hyper-V.

   ```powershell
   Enable-WindowsOptionalFeature -Online -FeatureName Microsoft-Hyper-V -All
   ```

2. Permite que tu usuario lo use.

   ```powershell
   Add-LocalGroupMember -SID S-1-5-32-578 -Member $env:USERNAME
   ```

3. Reinicia el equipo.

> [!WARNING]
> El segundo paso es un permiso amplio: los programas que abras podrán manejar máquinas virtuales y discos casi como un administrador. Si el equipo no es tuyo, consúltalo antes.

## KVM

Se hace una sola vez. Las órdenes son para Debian y Ubuntu:

1. Instala QEMU.

   ```sh
   sudo apt install qemu-system-x86 qemu-utils ovmf openssh-client
   ```

2. Permite que tu usuario lo use.

   ```sh
   sudo usermod -aG kvm $USER
   ```

3. Carga, ahora y en cada arranque, el canal con las máquinas.

   ```sh
   echo vhost_vsock | sudo tee /etc/modules-load.d/vhost_vsock.conf && sudo modprobe vhost_vsock
   ```

4. Cierra la sesión y vuelve a entrar.

## Contenedores

Instala Podman o Docker. Un contenedor arranca en un momento y ocupa muy poco, pero no es una máquina completa:

- **No sirve para todo.** No tiene servicios del sistema, discos propios ni registro de los programas que usas. El ejercicio que los necesita pide una máquina.
- **Al guardarlo** conserva sus archivos, pero no lo que estaba en marcha. Por eso no hay simulacros con contenedores.
- **Internet:** solo en Linux con Podman, `ip` y `nsenter`, porque con Docker vería tu red.
- **Direcciones:** con Docker, dos laboratorios no pueden usar las mismas a la vez.

## Ejercicios con Windows

1. Descarga la ISO que diga la certificación.
2. En **Imágenes**, elígela con **Elegir tu propio disco**.
3. Empieza el ejercicio. La primera vez, la aplicación instala Windows sola, en unos minutos.

Funcionan en Hyper-V, KVM y Proxmox VE. Se entra por el escritorio o por un terminal. En KVM, el escritorio necesita el visor de TigerVNC (`vncviewer`).

El laboratorio dice hasta cuándo funciona la evaluación. La de Windows 11 tiene que activarse por internet desde el primer día, o se apaga cada hora. La aplicación no activa nada.

## Qué se ha probado

| Entorno | Con qué |
| --- | --- |
| Hyper-V | Máquinas reales |
| KVM | Máquinas reales, en los equipos de GitHub |
| Contenedores | Reales, en Linux, con Podman y con Docker |
| Proxmox, Cisco, Oracle Cloud y AWS | Está en [Servidores y nube](remote.es.md#qué-se-ha-probado) |

---

Siguiente: **[Usar los laboratorios](labs.es.md)**
