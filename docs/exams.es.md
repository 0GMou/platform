# Hacer un simulacro

[English](exams.md) · [Guía](README.es.md)

## De principio a fin

<img src="images/guide/how-exams-work.svg" alt="Cuatro pasos numerados: una máquina, un reloj, una máquina congelada dentro de una caja de cristal y una hoja con el resultado" width="100%">

1. **Preparar.** Se crean las máquinas de todas las tareas. El reloj todavía no corre.
2. **Empezar el tiempo.** Cuando tú digas.
3. **Entregar.** Al hacerlo, o al acabar el tiempo, las máquinas se congelan y ya no puedes entrar.
4. **Resultado.** Muestra solo lo que diga la certificación, que puede ser nada, como en el examen real.

Antes de empezar ves las condiciones: cuánto dura, si puedes volver atrás, si se puede pausar y qué material está permitido.

Si la certificación tiene más tareas de las que caben, se sortean cada vez: tantas de cada tema como diga, siempre con una duración y una dificultad parecidas. También puedes repetir un intento con las mismas.

## Durante el simulacro

<img src="images/guide/exam.es.webp" alt="Un simulacro en marcha, con seis partes numeradas: el tiempo restante, las tareas, Entregar, las máquinas, el material permitido y Volver al inicio del ejercicio" width="100%">

1. **Tiempo restante.** Si el simulacro lo pide, también se ve en una ventana pequeña por encima de las demás.
2. **Tareas.** Puedes ir de una a otra, si la certificación lo permite. Cada una sigue como la dejaste.
3. **Entregar.**
4. **Máquinas** de la tarea en la que estás.
5. **Material permitido.**
6. **Volver al inicio del ejercicio** deshace solo esta tarea. Cada una tiene su propio punto de partida, así que un error no afecta a las demás, salvo que las condiciones digan que comparten las máquinas.

> [!IMPORTANT]
> Si no se puede pausar, el reloj sigue aunque cierres la aplicación. Solo se detiene mientras se preparan las máquinas de una tarea, y entonces no puedes ver ni la tarea ni las máquinas.

Mientras hay un simulacro abierto no se pueden hacer los tests ni los ejercicios de esa certificación, que podrían dar las respuestas.

## Sin internet

| El simulacro pide | Qué ocurre |
| --- | --- |
| Máquinas sin internet | Se quedan sin él. Tu equipo sigue igual |
| Todo el equipo sin internet | Solo si lo activas y lo confirmas. Si no, se corta solo en las máquinas |

El corte de todo el equipo afecta a tus demás programas. Lo hace un proceso aparte, que necesita el permiso de administrador y solo sabe hacer eso. El sistema lo deshace en cuanto ese proceso termina, también si la aplicación se cierra a la fuerza.

## Qué necesita

- **Máquinas completas.** No hay simulacros con contenedores ni en la nube, porque no pueden quedarse como estaban al pasar de una tarea a otra.
- **En Linux, para la ventana del tiempo:** un escritorio con X11 o con XWayland, como GNOME.
- **En Linux, para cortar internet en todo el equipo:** `nft` y `pkexec`. Si falta alguno, o si las máquinas están en un servidor, solo se corta en las máquinas.
